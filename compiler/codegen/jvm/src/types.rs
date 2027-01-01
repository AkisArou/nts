//! What a `HirType` is on the JVM: a descriptor, a computational kind, and a
//! verification type.
//!
//! # Three answers because the machine asks three questions
//!
//! The JVM has no integer type narrower than `int` *on the stack*, so a
//! `boolean`, a `byte` and a `short` are all computed as `int`s -- but a field
//! or a method parameter still spells itself `Z`, `B` or `S`, and the verifier
//! wants a fourth vocabulary again. Collapsing the three would be wrong in a
//! different place each time, so each has its own function and they are read
//! from the same match.
//!
//! # This backend's own ABI, deliberately
//!
//! Every integer narrower than 64 bits is `I` in a signature here, where the C
//! backend writes `int8_t` and `uint16_t`. Nothing links the two artifacts --
//! a class file and an object file never meet -- so the JVM lane is free to
//! take the spelling that cannot be got wrong, and the narrowing that *is*
//! observable arrives as an explicit `Convert` from the middle end rather than
//! being implied by a parameter's width.

use crate::program::JvmProgram;
use nts_codegen_common::symbols::jvm_class_name;
use nts_core::hir::{HirType, Layout, ManagedType};
use nts_jvm_emitter::{Kind, VType};

/// A Java entry carrier covers the complete proved numeric value domain.
#[must_use]
pub fn entry_descriptor(shape: Shape<'_>, ty: &HirType) -> Option<String> {
    if crate::entry::unsigned32(ty) {
        Some("J".to_owned())
    } else {
        descriptor(shape, ty)
    }
}

/// The two properties the tag *numbering* exists to make true.
///
/// Asserted at compile time rather than in a test, because they are facts about
/// two constants and there is no run in which they could differ. A backend that
/// depends on `tag >= OBJECT` meaning "object" should not build against a table
/// where that is false.
///
/// A renumbering that kept every name would pass a table comparison and make
/// `typeof f` answer `"object"` in every program, so these are stated
/// separately from the table rather than implied by it.
const _: () = assert!(
    nts_core::hir::tags::NULL > nts_core::hir::tags::OBJECT,
    "`typeof x === \"object\"` is emitted as `tag >= OBJECT`, so null must be inside that range"
);
const _: () = assert!(
    nts_core::hir::tags::FUNCTION < nts_core::hir::tags::OBJECT,
    "a closure must fall outside `tag >= OBJECT`, or `typeof f` answers \"object\""
);
const _: () = assert!(
    nts_core::hir::tags::SYMBOL < nts_core::hir::tags::OBJECT,
    "a symbol must fall outside `tag >= OBJECT`, or `typeof sym` answers \"object\""
);

/// The erased value: a tag beside a payload, mirroring the C struct.
/// What a managed type with no layout is carried as; see `descriptor`.
pub const OBJECT: &str = "java/lang/Object";

pub const VALUE: &str = "nts/rt/NtsValue";
pub const VALUE_DESCRIPTOR: &str = "Lnts/rt/NtsValue;";

/// `java.lang.String`, the JVM's name for it.
pub const STRING: &str = "java/lang/String";
pub const TEMPLATE: &str = "nts/rt/NtsTemplate";
pub const TEMPLATE_DESCRIPTOR: &str = "Lnts/rt/NtsTemplate;";
pub const STRING_DESCRIPTOR: &str = "Ljava/lang/String;";

/// The binary name of the class one layout becomes.
///
/// One class per `Layout`, not per source type: structural typing merges
/// `Point` and the anonymous `{ x: number; y: number }` of a literal into one
/// layout, and giving them separate classes would emit two classes that are the
/// same class and could not be passed to each other.
#[must_use]
pub fn class_name(package: &str, layout: &Layout) -> String {
    // **A bound foreign class is already a binary name and is not ours to
    // rename.** `com/probe/Box` names a class in somebody's jar; putting it
    // under `nts/gen/` and flattening the slashes gives
    // `nts/gen/com$probe$Box`, which is a class nobody has and which will not
    // verify against the jar the call site invokes into.
    //
    // The `/` is the test, matching `hir::lower`'s `is_foreign_name`: a name we
    // generate is a TypeScript identifier and cannot contain one.
    if nts_core::hir::runtime::is_foreign_layout_name(&layout.name) {
        return layout.name.clone();
    }
    jvm_class_name(package, &layout.name)
}

/// The class every value callable at the uniform entry is referred to as: one
/// abstract root per program declaring `erased_call`.
///
/// **Why one root rather than a signature class each.** After the erased-call
/// entry every closure in a program shares one ABI -- receiver, the program's
/// widest arity of erased parameters, an erased result (`uniform_params`) -- but
/// a closure class can extend only one signature class, and the runtime holds
/// closures at more than one: `assert`'s `Closure14` is stored at `Fn610__144`
/// and at `Fn79__144`, and two closures merged into one binding have no shared
/// base at all. 81 functions across the runtime were declined as "storing a
/// `ClosureN` where a `FnM` is declared" (blockers/two-closures-merged-at-one-
/// signature). Single inheritance cannot answer that; one root every callable
/// class extends can, and the entry it declares is the one every call site
/// already dispatches through.
///
/// **In a sub-package, so it is a name both no TypeScript declaration and every
/// Java compiler can spell.** It was `Erased-Callable`, whose `-` no
/// TypeScript identifier maps to -- and which `javac` cannot load either, so a
/// Java caller of any function taking a callback failed to compile ("cannot
/// access Erased-Callable"): the class is `Fn…`'s superclass and in public
/// descriptors. Every TypeScript class is emitted directly in `package` and a
/// `/` cannot appear in an identifier, so `package/erased/` is a namespace
/// none of them reaches.
#[must_use]
pub fn callable_class(package: &str) -> String {
    format!("{package}/erased/Callable")
}

/// Whether a layout is called at the uniform entry: it fills
/// `Program::erased_call_slot`, read at use because removing the unread
/// `closure_slot` would renumber the table.
#[must_use]
pub fn is_callable(program: &JvmProgram<'_>, layout: &Layout) -> bool {
    // Either uniform entry. A closure every call to which is inside a `try`
    // keeps only its raising entry -- the ordinary one is a different program
    // and prune drops what nothing calls -- and asking only the erased slot
    // made it not callable: no `Callable` root, so storing it where its
    // signature is declared was refused (2026-10-02, `run(() => fail())`).
    program
        .uniform_call_slots()
        .any(|slot| layout.methods.contains_key(&slot))
}

/// A function value's storage identity survives removal of its unused entries.
/// This proves the shared reference ABI, never a method that can be invoked.
#[must_use]
pub fn is_callable_storage(program: &JvmProgram<'_>, layout: &Layout) -> bool {
    is_callable(program, layout)
        || layout.types.iter().any(|ty| {
            nts_core::hir::has_a_closure_body(*ty) || program.signature_faces.contains_key(ty)
        })
}

/// Whether a layout is a *signature*: callable storage, and no closure's
/// own class. A value of a signature type is any closure the program can store
/// there, so it is referred to as [`callable_class`] -- unless the core calls
/// the signature typed; see [`reference_class`].
#[must_use]
pub fn is_signature(program: &JvmProgram<'_>, layout: &Layout) -> bool {
    is_callable_storage(program, layout)
        && !layout
            .types
            .iter()
            .any(|ty| nts_core::hir::is_closure_type(*ty))
}

/// Whether values of object type `id` are referred to as the root
/// ([`OBJECT`], what an erased managed reference is held as), so that
/// storing any object where the type is declared is an upcast.
///
/// It is a face's type promising nothing a JVM type could carry: a type an
/// interface identity names and no class identity does, whose layout has
/// no fields, no ordinary method slots and no layout extending it as a
/// superclass, and through which no access family reads. `Iterable<T>` in a
/// program that only stores a generator where it is declared is the case: the core
/// licenses the store as a vacuous prefix and C's cast is free. There is
/// nothing to split -- no member an interface could declare -- and no
/// holder evidence to split it by, since receivers and families are owed
/// to accesses through the face and there are none. A face with a field,
/// an ordinary slot or its own family keeps the split-face path. Populated
/// missing-field defaults whose actual body receiver is another type on this
/// merged layout do not promise a member through this type. A recognized
/// selector alone is insufficient: the source must publish the default, its
/// face must resolve, and the live body must have that distinct, co-located
/// owned receiver. Other populated field-family rows stay conservative.
///
/// **Per type, not per layout.** test262's `class C { method([]) {} }`
/// puts `C` and its parameter's `Iterable<T>` in one empty layout, and
/// `C`'s own type keeps the layout's class -- it is what `this` and
/// `instanceof` name -- while the face's type, which nothing can read
/// through, is the root. Per type is also per specialization:
/// `Iterable<number>` and `Iterable<string>` share that layout too, and a
/// family reading through one says nothing of the other. Only the shape --
/// fields, ordinary slots, a subclass -- is the layout's, because it is one
/// class. Field-family slot ownership remains per semantic face even when
/// materialization adds unrelated rows to that shared layout.
#[must_use]
pub fn root_typed(program: &JvmProgram<'_>, id: nts_semantic_schema::TypeId) -> bool {
    let Some(layout) = program.layout(id) else {
        return false;
    };
    !nts_core::hir::runtime::is_foreign_layout_name(&layout.name)
        && layout.fields.is_empty()
        && layout.methods.iter().all(|(&slot, body)| {
            program
                .selector_receiver(slot as usize, body)
                .is_some_and(|receiver| receiver != id && layout.types.contains(&receiver))
        })
        && !crate::hierarchy::extended_by_a_base(program, layout)
        && crate::hierarchy::identity_of(program, id).is_none()
        && program
            .interface_identities
            .iter()
            .any(|identity| identity.types.contains(&id))
        && !program
            .interface_access
            .families
            .iter()
            .any(|family| family.face == id)
}

/// The class a value of object type `id` is referred to as, in a
/// descriptor and in a frame alike: the root for a type with no layout
/// (see `descriptor`) or a [`root_typed`] one, and otherwise its layout's
/// [`reference_class`]. One function, because a frame and a field that
/// disagree about a slot do not verify.
#[must_use]
pub fn object_reference(
    package: &str,
    program: &JvmProgram<'_>,
    id: nts_semantic_schema::TypeId,
) -> String {
    match program.layout(id) {
        Some(layout) if !root_typed(program, id) => reference_class(package, program, layout),
        _ => OBJECT.to_owned(),
    }
}

/// The class a value of this layout's type is referred to as -- in a
/// descriptor, a frame, a dispatch -- which is [`class_name`] except for a
/// signature called through the uniform entries and a split face. A
/// [`root_typed`] type is referred to as the root before its layout is
/// asked ([`object_reference`]).
/// Constructing, declaring and naming a class still use `class_name`: a
/// signature class is still written, and still what a closure with a
/// signature base extends; a split face's class still holds its fields, and
/// its values are referred to as the interface every holder implements
/// (`split_faces`).
///
/// A signature the core calls typed ([`is_typed_signature`]) is referred to as
/// its own class, which declares the typed `call` every closure under it
/// fills, so a call through it is `invokevirtual Fn….call` at the written
/// descriptor. Any other signature's value may be any callable the program
/// stores there, so it is referred to as the root, which declares only the
/// uniform entries.
#[must_use]
pub fn reference_class(package: &str, program: &JvmProgram<'_>, layout: &Layout) -> String {
    if program.is_split(layout) {
        crate::split_faces::interface_name(package, layout)
    } else if is_signature(program, layout)
        && !crate::hierarchy::is_interface(program, layout)
        && !is_typed_signature(program, layout)
    {
        callable_class(package)
    } else {
        class_name(package, layout)
    }
}

/// Whether the core calls this signature through its typed entry
/// (`Program::typed_signatures`): every closure that can arrive at it extends
/// it and fills `closure_slot` at its written descriptor.
#[must_use]
pub fn is_typed_signature(program: &JvmProgram<'_>, layout: &Layout) -> bool {
    program.typed_signatures.contains(&layout.name)
}

/// The class `new` allocates for a layout: its own, except for one this backend
/// emits as a JVM **interface**, which has no constructor.
///
/// Structural typing can put an object literal into an interface's layout --
/// web-platform's `private readonly owner = {}` shares `EventTargetLike`'s,
/// empty either way -- and `new nts/gen/EventTargetLike` is an
/// `InstantiationError` at run time that the verifier waves through
/// (`JvmVerify`'s UNRESOLVED found it as `EventTargetLike.<init>()V` in nine
/// modules). Such a layout gets a final `X$Object implements X` with a default
/// constructor. Allocation names it, and so does a test for the objects built as
/// `X` alone (`JvmProgram::built_interface`); every descriptor, cast and other
/// `instanceof` still names the interface, which it is an instance of.
#[must_use]
pub fn instance_class(package: &str, program: &JvmProgram<'_>, layout: &Layout) -> String {
    if crate::hierarchy::is_interface(program, layout) {
        format!("{}$Object", class_name(package, layout))
    } else {
        class_name(package, layout)
    }
}

/// The binary name of the empty subclass one class gets when it shares a
/// layout with another.
///
/// `A__B` beside `A__A` under the layout's own `A`, which is the C lane's
/// `NtsObj_A__B` convention so the two artifacts name the same thing.
#[must_use]
pub fn identity_class_name(
    package: &str,
    layout: &Layout,
    class: &nts_core::hir::ClassIdentity,
) -> String {
    class.source.as_ref().map_or_else(
        || jvm_class_name(package, &format!("{}__{}", layout.name, class.name)),
        |source| source_class_name(package, source, &layout.name),
    )
}

fn source_class_name(
    package: &str,
    source: &nts_core::hir::NamedClassSource,
    physical: &str,
) -> String {
    use crate::generated_members::escaped_name;
    let module = source
        .module
        .split('/')
        .filter(|part| !part.is_empty())
        .map(escaped_name)
        .collect::<Vec<_>>()
        .join("/");
    let scopes = source
        .scopes
        .iter()
        .map(|part| escaped_name(part))
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "{package}/identity/{module}/{scopes}$layout${}",
        escaped_name(physical)
    )
}

/// The class written for a class extending a typed array
/// ([`nts_core::hir::ViewClass`]): a subclass of its element's runtime view,
/// or of the view class it extends.
#[must_use]
pub fn view_class_name(package: &str, view: &nts_core::hir::ViewClass) -> String {
    match (&view.source, view_class(&view.element)) {
        (Some(source), Some(element)) => source_class_name(package, source, element),
        _ => jvm_class_name(package, &view.name),
    }
}

pub(crate) fn view_parent_class(
    package: &str,
    program: &JvmProgram<'_>,
    view: &nts_core::hir::ViewClass,
) -> Option<String> {
    let element = view_class(&view.element)?;
    Some(
        view.base
            .and_then(|base| program.view_classes.get(base))
            .map_or_else(|| element.to_owned(), |base| view_class_name(package, base)),
    )
}

/// A promise: a settled-or-not value and the frames waiting on it.
pub const PROMISE: &str = "nts/rt/NtsPromise";

/// The environment, which owns the platform slot and the completion lane.
pub const ENV: &str = "nts/rt/NtsEnv";
/// The interface a lane-carrying closure implements, so the crossing can set
/// its lane without knowing its class -- the argument is usually erased there.
pub const LANE_BOUND: &str = "nts/rt/NtsLaneBound";
/// The boundary helpers a callback from a foreign thread goes through.
pub const FOREIGN: &str = "nts/rt/NtsForeign";

/// The parameterised form of a type, when the descriptor cannot carry it.
///
/// **The JVM erases generics, so this is the only way a Java caller sees them.**
/// `Map<String, String>` and a raw `Map` have the same descriptor and the same
/// bytes at every call; `javac` reads the `Signature` attribute instead when it
/// type-checks against a class file, which is how a Kotlin or Scala jar's
/// generics are visible from Java at all.
///
/// **A signature must erase to its descriptor**, which is why `NtsMap` and
/// `NtsSet` carry type parameters of their own. Writing
/// `Ljava/util/Map<...>;` here instead would erase to `java/util/Map` where the
/// descriptor says `nts/rt/NtsMap`, and that is a malformed attribute rather
/// than a convenient lie.
///
/// The arguments are the classes the table *actually stores*, measured by
/// reading `getClass()` on the Java side rather than inferred: `String` for a
/// string, **`Double`** for a number, `Boolean` for a boolean. A type argument
/// cannot be a primitive, so a `number` key is `java.lang.Double` and not `D`.
#[must_use]
pub fn parameterised(shape: Shape<'_>, ty: &HirType) -> Option<String> {
    let boxed = |inner: &HirType| -> Option<String> {
        Some(match inner {
            HirType::Managed(ManagedType::String) => "Ljava/lang/String;".to_owned(),
            HirType::Bool => "Ljava/lang/Boolean;".to_owned(),
            HirType::Int { .. } | HirType::Float { .. } => "Ljava/lang/Double;".to_owned(),
            HirType::Erased => "Ljava/lang/Object;".to_owned(),
            other => descriptor(shape, other)?,
        })
    };
    match ty {
        HirType::Managed(ManagedType::Map(key, value)) => {
            Some(format!("L{MAP}<{}{}>;", boxed(key)?, boxed(value)?))
        }
        HirType::Managed(ManagedType::Set(element)) => {
            Some(format!("L{SET}<{}>;", boxed(element)?))
        }
        _ => None,
    }
}

/// How a `void` interface member is delivered through the inbox.
///
/// The runtime carries a holder for each of these shapes already, so a closure
/// that implements the matching interface can be posted with no generated
/// holder class -- which is the whole reason the shapes are a fixed set rather
/// than anything a jar declares. A member outside them cannot be delivered and
/// is refused by name.
#[derive(Debug)]
pub struct Deliverable {
    /// The `Nts*Callback` the closure must also implement.
    pub interface: &'static str,
    /// That interface's single method, which the closure gets a body for.
    pub method: &'static str,
    /// The `NtsForeign.deliver*` a bridge calls to hand the call over.
    pub deliver: &'static str,
    /// That helper's descriptor.
    pub delivers: &'static str,
}

/// The delivery for a bridge descriptor, when there is one.
#[must_use]
pub fn deliverable(descriptor: &str) -> Option<Deliverable> {
    if !descriptor.ends_with(")V") {
        return None;
    }
    Some(match descriptor {
        "()V" => Deliverable {
            interface: "nts/rt/NtsCallback",
            method: "()V",
            deliver: "deliver",
            delivers: "(Lnts/rt/NtsLaneBound;)Z",
        },
        "([B)V" => Deliverable {
            interface: "nts/rt/NtsBytesCallback",
            method: "([BDD)V",
            deliver: "deliverBytes",
            delivers: "(Lnts/rt/NtsLaneBound;[B)Z",
        },
        "(D)V" => Deliverable {
            interface: "nts/rt/NtsNumberCallback",
            method: "(D)V",
            deliver: "deliverNumber",
            delivers: "(Lnts/rt/NtsLaneBound;D)Z",
        },
        "(Ljava/lang/String;)V" => Deliverable {
            interface: "nts/rt/NtsTextCallback",
            method: "(Ljava/lang/String;)V",
            deliver: "deliverText",
            delivers: "(Lnts/rt/NtsLaneBound;Ljava/lang/String;)Z",
        },
        _ => return None,
    })
}
/// The field a closure carries its lane in; see `foreign_bridges`.
pub const ENV_MEMBER: &str = crate::generated_members::ENV_MEMBER;
/// The descriptor for [`ENV`].
pub const ENV_DESCRIPTOR: &str = "Lnts/rt/NtsEnv;";
pub const PROMISE_DESCRIPTOR: &str = "Lnts/rt/NtsPromise;";

/// The interface a suspended function's frame implements, so the loop can run
/// it. Created by this backend rather than recovered from the IR: `Suspend`
/// names a frame and a function, and both are emitted here.
/// The interface a zero-argument closure declares, so the runtime can call it
/// without knowing its class. See `NtsCallback`.
pub const CALLBACK: &str = "nts/rt/NtsCallback";

pub const RESUMABLE: &str = "nts/rt/NtsResumable";

/// The callback ABI: a descriptor, and the `nts.rt` interface a generated class
/// with that shape implements.
///
/// **Keyed by descriptor, not by name.** A runtime that reached a closure by
/// its class would name `nts/gen/Closure7`, and the 7 counts closures in source
/// order -- so adding a line somewhere else in the program renames the thing
/// the runtime calls. Naming the shape instead is stable under every edit that
/// does not change the shape, which is the property an ABI needs.
///
/// It is deliberately not a grid over argument kinds. A generated family of
/// `NtsCall_DLD` interfaces would cover shapes nothing uses and would still
/// miss the first one that mattered; each entry here exists because a fixed
/// intrinsic takes it, and the drift test asserts the Java side agrees.
pub const CALLBACKS: &[(&str, &str)] = &[
    ("()V", CALLBACK),
    ("(D)V", "nts/rt/NtsNumberCallback"),
    ("(Ljava/lang/String;)V", "nts/rt/NtsTextCallback"),
    (
        "(Ljava/lang/String;Ljava/lang/String;)V",
        "nts/rt/NtsTextPairCallback",
    ),
    ("([BDD)V", "nts/rt/NtsBytesCallback"),
];

/// The interface a class whose `call` has this descriptor implements, if any.
#[must_use]
pub fn callback_interface(descriptor: &str) -> Option<&'static str> {
    CALLBACKS
        .iter()
        .find(|(shape, _)| *shape == descriptor)
        .map(|&(_, name)| name)
}

/// Whether this is one of the callback interfaces, which is what decides
/// whether an argument may be coerced into it rather than refused.
#[must_use]
pub fn is_callback_interface(descriptor: &str) -> bool {
    CALLBACKS.iter().any(|(_, name)| {
        descriptor.len() == name.len() + 2
            && descriptor.starts_with('L')
            && descriptor.ends_with(';')
            && &descriptor[1..descriptor.len() - 1] == *name
    })
}

pub(crate) use nts_core::hir::memory::ArrayGrowth;

/// A descriptor's program and the array representation of its position.
#[derive(Clone, Copy, Debug)]
pub struct Shape<'a> {
    pub program: &'a JvmProgram<'a>,
    pub(crate) array_growth: ArrayGrowth,
    /// The package generated classes land in, as a binary-name prefix.
    ///
    /// **A whole-program fact that changes a type's spelling, which is what
    /// this struct is for.** It was `nts/gen` baked into `symbols::
    /// jvm_class_name`, and `docs/records/notebooks/jvm-interop.md` listed that under packaging
    /// gaps: a shipped library cannot have its classes in `nts.gen`, and
    /// `package_jvm` refused a jar whose config asked for anything else rather
    /// than emitting classes somewhere other than where the declaration says.
    pub package: &'a str,
}

/// What a program gets when nothing names a package.
pub const DEFAULT_PACKAGE: &str = "nts/gen";

impl<'a> Shape<'a> {
    #[must_use]
    pub fn of(program: &'a JvmProgram<'a>) -> Self {
        Self::packaged(program, DEFAULT_PACKAGE)
    }

    #[must_use]
    pub fn packaged(program: &'a JvmProgram<'a>, package: &'a str) -> Self {
        Self {
            program,
            array_growth: ArrayGrowth::Fixed,
            package,
        }
    }

    pub(crate) fn array(self, array_growth: ArrayGrowth) -> Self {
        Self {
            array_growth,
            ..self
        }
    }

    pub(crate) fn value(self, func: &nts_core::hir::Func, value: nts_core::hir::ValueId) -> Self {
        let growth = self
            .program
            .function_index(func)
            .map_or(ArrayGrowth::Fixed, |at| {
                self.program.arrays.value(at, value)
            });
        self.array(growth)
    }

    pub(crate) fn parameter(self, func: &nts_core::hir::Func, index: usize) -> Self {
        self.array(self.program.array_parameter(func, index))
    }

    pub(crate) fn returned(self, func: &nts_core::hir::Func) -> Self {
        self.array(self.program.array_return(func))
    }

    pub(crate) fn global(self, index: usize) -> Self {
        self.array(self.program.arrays.global(index))
    }

    pub(crate) fn field(self, owner: &Layout, at: usize) -> Self {
        self.array(self.program.array_field(owner, at))
    }
}

/// The wrapper class for a growable array of this element type.
///
/// **One function, three callers** -- the descriptor, the frame entry, and the
/// operations. The first version had the choice written out at each, and the
/// two that disagreed disagreed about `boolean`: one refused it and one would
/// have widened it into the `double` wrapper, which answers `1` where the
/// language answers `true`.
#[must_use]
pub fn wrapper(element: &HirType) -> Option<&'static str> {
    Some(match descriptor_of_element(element)? {
        "D" => "nts/rt/NtsArrayD",
        "Z" => "nts/rt/NtsArrayZ",
        _ => "nts/rt/NtsArrayL",
    })
}

/// Which storage width an element type belongs to.
///
/// A boolean is its own, not widened into the `double` one: `true` and `1` are
/// different answers, and an array is the one place this backend cannot let the
/// operand stack's `int` stand in for both.
///
/// A bigint is a reference on this backend (`NtsBigInt`, see [`descriptor`]),
/// so its array is a reference array like a string's. Without the arm every
/// `bigint[]` was declined as "a return type with no representation" in any
/// program that grows an array, while C agreed.
fn descriptor_of_element(element: &HirType) -> Option<&'static str> {
    Some(match element {
        HirType::Float { bits: 64 } | HirType::Int { .. } => "D",
        HirType::Bool => "Z",
        HirType::Erased | HirType::BigInt | HirType::Managed(_) => "L",
        _ => return None,
    })
}

/// A descriptor a *field* may carry, which is not every descriptor.
///
/// JVMS 4.3.2 makes a field descriptor a `FieldType`, and `V` is only ever a
/// return descriptor. A class file carrying `V someField` is not wrong so much
/// as unloadable: it is rejected with `ClassFormatError` by the *classloader*,
/// on whichever program happens to reach it, which is the one kind of mistake
/// this backend can make that no test of ours observes.
///
/// [`descriptor`] serves returns as well as fields, so it answers `Some("V")`
/// for `HirType::Void` -- asserted two tests below -- and the field path could
/// not tell that from a representable type by asking it alone.
///
/// **Reachable since an abstract generator gained a `yielded` field.**
/// `Generator<void, void, string>` is driven entirely by what the caller passes
/// to `next(v)`: its elements go in rather than out, so it has no element type
/// and the shared prefix has nothing to put in that slot. No *frame* ever hit
/// this, because a frame is built only for a generator that lowers; the
/// abstract layout is emitted whenever a signature names one.
///
/// The compiler lane refuses it upstream, and this is the same refusal at the
/// site that would emit it. **A guard inherited from a caller is not a guard**
/// -- `docs/records/0295` -- and relying on that one would make an unloadable
/// class the failure mode if it ever narrowed.
#[must_use]
pub fn field_descriptor(shape: Shape<'_>, ty: &HirType) -> Option<String> {
    match descriptor(shape, ty) {
        Some(d) if d == "V" => None,
        other => other,
    }
}

/// The interface every generated class implements to say how its objects
/// print (`Program::printed`), through [`PRINT`]: `runtime/c` reads the same
/// answer off a descriptor's `to_string`. See `NtsPrintable`.
pub const PRINTABLE: &str = "nts/rt/NtsPrintable";

/// [`PRINTABLE`]'s one method, `()Ljava/lang/String;`.
pub const PRINT: &str = crate::generated_members::PRINT;

/// The interface a generated class implements to say what a function of it is
/// called (`Program::function_names`), through [`NAME`]: `runtime/c` reads the
/// same answer off a descriptor's `function_name`. See `NtsNamed`.
pub const NAMED: &str = "nts/rt/NtsNamed";

/// [`NAMED`]'s one method, `()Ljava/lang/String;`.
pub const NAME: &str = crate::generated_members::NAME;

/// The interface a generated class implements to say what it is called in the
/// program where its JVM name is not that: `runtime/c`'s descriptor name. See
/// `NtsClassNamed`.
pub const CLASS_NAMED: &str = "nts/rt/NtsClassNamed";

/// [`CLASS_NAMED`]'s one method, `()Ljava/lang/String;`.
pub const CLASS_NAME: &str = crate::generated_members::CLASS_NAME;

/// The fixed string-message projection of an actual generated object layout.
pub const THROWN_MESSAGE_INTERFACE: &str = "nts/rt/NtsThrownMessage";

/// [`THROWN_MESSAGE_INTERFACE`]'s borrowed string result, `()Ljava/lang/String;`.
pub const THROWN_MESSAGE: &str = crate::generated_members::THROWN_MESSAGE;

/// The field an object carries its optional-property presence bits in.
///
/// `runtime/c` puts them in the header's spare flag bits -- 26 of them above
/// `NTS_COLOR_MASK`, free because the word already exists. **There is no header
/// here.** These objects live in the platform collector's heap, so an
/// object is a plain JVM instance with no word of ours to borrow, and the bits
/// need a field of their own.
///
/// It is a full `int`, so this lane has 32 bits where C has 26. The index the
/// lowering passes is zero-based and C adds `NTS_PRESENCE_SHIFT` to clear its
/// own flags; nothing shares this word, so bit `i` is bit `i`.
pub const PRESENCE: &str = crate::generated_members::PRESENCE;

/// The interface a root carrying [`PRESENCE`] implements, so a value whose
/// class is not known until run time can still be asked.
///
/// `nts_presence_has_value` is the one presence helper whose receiver has no
/// declared type the backend can name -- `"k" in v` where `v` is `object`.
/// `runtime/c` needs no class because the bits are in a header every object
/// has; this lane's are a field whose owner differs per hierarchy. See
/// `nts/rt/NtsPresence`.
pub const PRESENCE_INTERFACE: &str = "nts/rt/NtsPresence";

/// The accessor [`PRESENCE_INTERFACE`] declares. Not `$presence`: a field and
/// the method that reads it cannot share a name in a class file's member table
/// without the two being told apart by descriptor, which is the NTS4013 hazard
/// one level over.
pub const PRESENCE_MEMBER: &str = crate::generated_members::PRESENCE_MEMBER;

/// The other half of [`PRESENCE_INTERFACE`], for a write through an interface.
pub const PRESENCE_STORE: &str = crate::generated_members::PRESENCE_STORE;

/// The shared storage under [`MAP`] and [`SET`]: an insertion-ordered
/// `SameValueZero` table, and the owner of every helper that does not care which
/// of the two it was handed.
pub const TABLE: &str = "nts/rt/NtsTable";
/// A JavaScript `Map`, and a `java.util.Map`. Also carries `ManagedType::Table`
/// -- a `Record<string, V>` -- whose storage that type's own comment calls
/// identical, deliberately.
pub const MAP: &str = "nts/rt/NtsMap";
/// A JavaScript `Set`, and a `java.util.Set`.
///
/// **A separate class as of 2026-09-15, and the reason is the Java face.** One
/// class served both, carrying a boolean for which it was, so it implemented
/// `java.util.Map` whichever it was -- and a TypeScript `Set` reached a Java
/// caller as a `Map` whose values equalled its keys. `javac` will not compile a
/// class implementing both `Map` and `Set`, because `remove` differs only in
/// return type. The kind is the class now instead of a bit, which also makes
/// `nts_is_map` and `nts_is_set` two `instanceof`s that cannot both be true.
pub const SET: &str = "nts/rt/NtsSet";
/// A typed `JSON.parse`'s scan and reads over its tape (`ops::json_external`).
pub const JSON: &str = "nts/rt/NtsJson";
/// A `Date`: a `double` and an identity, and the two operations that reach it.
pub const DATE: &str = "nts/rt/NtsDate";
/// A `RegExp`'s identity and index, backed by an immutable generated matcher.
pub const REGEXP: &str = "nts/rt/NtsRegExp";
/// A symbol: a description and an identity, and five operations.
pub const SYMBOL: &str = "nts/rt/NtsSymbol";

/// An `ArrayBuffer`: a `byte[]` that is null once detached, its length, and
/// its maximum. One class whether or not it is resizable -- `transfer` moves a
/// resizable buffer's bytes into a fixed one, so the two are not different
/// types to anything that holds a result.
pub const BUFFER: &str = "nts/rt/NtsBuffer";

/// A `DataView`: a buffer, an offset, and a length that may track the buffer's.
pub const VIEW: &str = "nts/rt/NtsDataView";

/// The marker a generated tuple class carries, so `Array.isArray` can answer.
///
/// `runtime/c` reads `NTS_KIND_TUPLE` off the descriptor. There is no
/// descriptor here -- these objects live in the platform collector's heap --
/// so the nominal fact goes where `instanceof` can read it, which on
/// this platform is an interface.
pub const TUPLE: &str = "nts/rt/NtsTuple";

/// The base every typed-array class extends.
///
/// The properties -- `length`, `byteLength`, `byteOffset`, `buffer` -- are
/// declared here and take a base-typed receiver, so they need no per-element
/// dispatch. Only construction does, because only construction has to *name* a
/// class rather than accept one.
pub const VIEW_BASE: &str = "nts/rt/NtsView";

/// What a typed array and a `DataView` share, which nothing here can name yet.
///
/// `nts/rt/NtsAnyView` holds the `buffer`, `offset` and `declared` that both
/// kinds carried separately, and both now extend it. It is the JVM half of
/// `ArrayBufferView` -- the union a function takes when it wants "some window
/// on these bytes" and reads `buffer` or `byteOffset` without caring which kind
/// arrived.
///
/// **Deliberately not mapped from anything.** `ManagedType` has `View(element)`
/// and `DataView` and no variant for the union, so no program can produce a
/// value of it and there is nothing for this to be the descriptor of. The same
/// arrangement as the three view classes above that no `HirType` reaches: the
/// runtime half is written and the middle end supplies the type when it has
/// one. What it must *not* do meanwhile is guess -- answering `NtsAnyView`
/// where a program said `Uint8Array` would lose every element accessor and
/// every one of the eleven monomorphic call sites record 0182 measured.
pub const ANY_VIEW: &str = "nts/rt/NtsAnyView";

/// The class for a typed array over `element`.
///
/// Eleven classes rather than one with a kind field, and the difference is
/// measured: record 0182 has a monomorphic `getAt` at 0.177 ns against 0.924 ns
/// through the generic pair, because a monomorphic call site inlines to a shift
/// and a load and a switch on a kind does not.
///
/// **Eight of the eleven.** `NtsViewU8C`, `NtsViewI64` and `NtsViewU64` exist in
/// `runtime/jvm` and are reachable from Java, and `hir::builtin`'s
/// `typed_array_element` names neither `Uint8ClampedArray` nor the two bigint
/// arrays -- so no program can produce a `View` over them and this returns
/// `None`, which is a refusal by name. When the middle end gains them, the
/// runtime half is already written and oracle-verified; what it must *not* do
/// is guess that an unsigned 8-bit element might have been the clamped one,
/// because clamping and wrapping disagree on exactly the inputs typed-array
/// code is written for.
#[must_use]
pub fn view_class(element: &HirType) -> Option<&'static str> {
    Some(match element {
        HirType::Int {
            bits: 8,
            signed: true,
        } => "nts/rt/NtsViewI8",
        HirType::Int {
            bits: 8,
            signed: false,
        } => "nts/rt/NtsViewU8",
        HirType::Int {
            bits: 16,
            signed: true,
        } => "nts/rt/NtsViewI16",
        HirType::Int {
            bits: 16,
            signed: false,
        } => "nts/rt/NtsViewU16",
        HirType::Int {
            bits: 32,
            signed: true,
        } => "nts/rt/NtsViewI32",
        HirType::Int {
            bits: 32,
            signed: false,
        } => "nts/rt/NtsViewU32",
        HirType::Float { bits: 32 } => "nts/rt/NtsViewF32",
        HirType::Float { bits: 64 } => "nts/rt/NtsViewF64",
        _ => return None,
    })
}
pub const MAP_DESCRIPTOR: &str = "Lnts/rt/NtsMap;";
/// The descriptor for [`SET`].
pub const SET_DESCRIPTOR: &str = "Lnts/rt/NtsSet;";
/// The descriptor for [`TABLE`], which is what a helper shared by both takes.
pub const TABLE_DESCRIPTOR: &str = "Lnts/rt/NtsTable;";

/// The fixed networking intrinsics: the one runtime class a *program* reaches
/// by an intrinsic rather than by a type.
///
/// A facade over `NtsSocket` and `NtsEnv` rather than either of them. The
/// entries pointed at `NtsSocket` while they were four scalar calls, and that
/// stopped being honest the moment `connect` and `read` arrived: those need an
/// environment and a completion credit, which are not the socket layer's to
/// decide. One class that *is* the table keeps "what a program may call"
/// answerable by reading one file.
pub const WEB: &str = "nts/rt/NtsWeb";

/// The 128-bit integer, which the JVM has no primitive for.
pub const BIGINT: &str = "nts/rt/NtsBigInt";
/// The foreign boundary: callbacks arriving from Java, and the `number[]` to
/// Java-primitive-array copies. Public, unlike `NtsArrays`, which is an
/// internal helper a generated class cannot legally touch -- reaching for it
/// was `IllegalAccessError` at run time and nothing at compile time.
pub const ARRAYS: &str = "nts/rt/NtsForeign";
pub const BIGINT_DESCRIPTOR: &str = "Lnts/rt/NtsBigInt;";

/// The descriptor a method **returning** `ty` is declared with: `V` for `never`.
///
/// [`descriptor`] serves fields as well as returns, and it answers `None` for
/// `never` deliberately -- a field of that type has no spelling, and a test below
/// asserts it. A *return* position does have one: a method that never completes
/// normally returns nothing, which is `V`. The C backend declares such a function
/// `void` and the LLVM backend spells it in its own `return_ty_of`, each with the
/// same sentence beside it -- the function never returns, and nothing reads a value
/// it does not produce.
///
/// Written because this was the one backend of the three with nowhere to put that
/// fact, so `if (bad) fail(msg)` -- an ordinary guard clause -- was refused here as
/// "a return type with no representation" while C emitted it.
#[must_use]
pub fn return_descriptor(shape: Shape<'_>, ty: &HirType) -> Option<String> {
    if matches!(ty, HirType::Never) {
        return Some("V".to_owned());
    }
    if let HirType::PossiblyUndefined(payload) = ty {
        return crate::optional::returns(payload);
    }
    descriptor(shape, ty)
}

/// The descriptor for a parameter, result or field.
///
/// `None` is a type this backend cannot represent yet, which is a refusal by
/// name rather than a guess.
#[must_use]
// Two arms return `None` for two different reasons, and merging them to satisfy
// `match_same_arms` would put "no class to name" and "control reached a value of
// type `never`" behind one pattern. The comments are the point.
#[allow(clippy::match_same_arms)]
pub fn descriptor(shape: Shape<'_>, ty: &HirType) -> Option<String> {
    let program = shape.program;
    Some(match ty {
        HirType::PossiblyUndefined(payload) => {
            if !crate::optional::reference(payload) {
                return None;
            }
            "Ljava/lang/Object;".to_owned()
        }
        HirType::Void => "V".to_owned(),
        HirType::Bool => "Z".to_owned(),
        HirType::Int { bits: 64, .. } => "J".to_owned(),
        HirType::Int { .. } => "I".to_owned(),
        HirType::Float { bits: 32 } => "F".to_owned(),
        HirType::Float { .. } => "D".to_owned(),
        // **A type with no layout is `java/lang/Object` rather than a refusal**,
        // and that is what the other two lanes already do: `hir::layouts` holds
        // "every object type the program *uses*", so an absent one is a type
        // nothing in this program materialises. C gives such a field an opaque
        // pointer and LLVM gives it `ptr`; neither has to name a class, and
        // this backend does, which is the whole of the difference.
        //
        // It is sound for the same reason it is necessary. Nothing can
        // construct a value of a type with no layout, so such a field holds
        // null or something that arrived from outside the compiled set, and
        // there is no class the program could name to cast it to. Refusing
        // instead declined five accessors in `tooling/config` -- ordinary
        // TypeScript, `Config.workspace: Workspace`, where `Workspace` is an
        // interface this program reads and never builds.
        //
        // The fallback is here rather than at the field, so every `getfield`,
        // `putfield` and signature asks one question and gets one answer.
        HirType::Managed(ManagedType::Object(id)) => {
            nts_jvm_emitter::descriptor::object(&object_reference(shape.package, program, *id))
        }
        // UTF-16 code units with a compact one-byte/two-byte representation --
        // which is what `NtsString` implements by hand and what JavaScript's
        // string *is*. `length`, `charAt`, `substring` and `equals` are already
        // the language's semantics, and JIT intrinsics besides.
        HirType::Managed(ManagedType::String) => STRING_DESCRIPTOR.to_owned(),
        // A tag beside a payload, the same three fields and the same tag
        // numbering as the C struct -- so `hir::tags` stays one fact and
        // `typeof x === "object"` stays the single comparison `tag >= OBJECT`,
        // which erasing to a bare `Object` and testing with `instanceof` would
        // throw away.
        HirType::Erased => VALUE_DESCRIPTOR.to_owned(),
        // Two `long`s in a `final class`, not `BigInteger`. This compiler's
        // `bigint` is exactly 128 bits and refuses a literal that does not fit,
        // so `BigInteger` would be *more* correct than the C lane -- and the
        // two would then disagree on precisely the inputs that matter, with
        // `agrees_with_c` as the oracle because node's arbitrary precision is
        // not one.
        HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt) => {
            BIGINT_DESCRIPTOR.to_owned()
        }
        // `Map` and `Table` are one runtime class, and their keys and values
        // are erased -- which is why the payload types in `ManagedType::Map` are
        // for the compiler rather than the runtime, exactly as that type's own
        // comment says. This is not a monomorphization, and the pairing is that
        // comment's "expected shape" rather than an oversight.
        HirType::Managed(ManagedType::Map(..) | ManagedType::Table(..)) => {
            MAP_DESCRIPTOR.to_owned()
        }
        // **`Set` is its own class**, so that a `Set` crossing to Java is a
        // `java.util.Set`. The storage is still the shared table; see [`SET`].
        HirType::Managed(ManagedType::Set(_)) => SET_DESCRIPTOR.to_owned(),
        // One runtime class whatever it settles with, which is what
        // `ManagedType::Promise`'s payload type says it is for: the payload is
        // in the type for the *compiler*, to choose which `fulfill` to emit and
        // how to read the value back. Not a monomorphization.
        HirType::Managed(ManagedType::Promise(_)) => PROMISE_DESCRIPTOR.to_owned(),
        HirType::Managed(ManagedType::Template) => TEMPLATE_DESCRIPTOR.to_owned(),
        HirType::Managed(ManagedType::Array(element)) => match shape.array_growth {
            ArrayGrowth::Fixed => nts_jvm_emitter::descriptor::array_of(&field_descriptor(
                shape.array(ArrayGrowth::Mixed),
                element,
            )?),
            ArrayGrowth::Growable => nts_jvm_emitter::descriptor::object(wrapper(element)?),
            ArrayGrowth::Mixed => {
                field_descriptor(shape.array(ArrayGrowth::Mixed), element)?;
                "Ljava/lang/Object;".to_owned()
            }
        },
        // A window onto a buffer, and a *different class per element* -- which
        // is the one place this backend's shape differs from `runtime/c`'s,
        // where one `NtsView` struct carries a kind. The C header says why the
        // JVM may do this: "ordinary indexed access is emitted inline by the
        // backends, because a call per element is not a price a typed array can
        // pay", and a monomorphic receiver is what makes that inlining land.
        HirType::Managed(ManagedType::View(element)) => {
            nts_jvm_emitter::descriptor::object(view_class(element)?)
        }
        // A `double` and an identity, which is what the `NtsDate` struct in
        // `nts_runtime.h` is once the collector's header is the platform's.
        // Two operations reach it and both are about the same field; it is a
        // class rather than a bare `double` because two `new Date(0)` are
        // different objects and a `Date | null` needs an absence a `double`
        // has no room for.
        HirType::Managed(ManagedType::Date) => nts_jvm_emitter::descriptor::object(DATE),
        HirType::Managed(ManagedType::RegExp) => nts_jvm_emitter::descriptor::object(REGEXP),
        HirType::Managed(ManagedType::Identity) => "Ljava/lang/Object;".to_owned(),
        HirType::Managed(ManagedType::Region) => return None, // native counting only
        // A description and an identity. The identity is the whole of it --
        // two symbols with the same description are different values -- so it
        // is a class, and `NtsMap` keys it by reference through the `default`
        // arm of `sameKey` rather than through any tagged one.
        HirType::Managed(ManagedType::Symbol) => nts_jvm_emitter::descriptor::object(SYMBOL),
        // An `ArrayBuffer`: bytes, and the two things that can happen to them.
        //
        // **One class for fixed and resizable both**, which is the question the
        // placeholder here declined to answer. A separate class for each would
        // make `transfer` change a buffer's *type* -- it can hand a resizable
        // buffer's contents to a fixed one -- so a variable holding the result
        // would have no single class, and every view would need two shapes to
        // point at. Resizability is a field.
        HirType::Managed(ManagedType::Buffer) => nts_jvm_emitter::descriptor::object(BUFFER),
        HirType::Managed(ManagedType::DataView) => nts_jvm_emitter::descriptor::object(VIEW),
        // A view whose element type the declaration does not name, which is
        // the one class that *is* the union: `NtsViewU8` and `NtsViewF64` are
        // different classes, and both reach `NtsAnyView` through `NtsView`,
        // while `NtsDataView` extends it directly. So the descriptor exists
        // and `Ljava/lang/Object;` -- which would have compiled and failed the
        // verifier at the first use -- is not needed.
        //
        // **Passing a concrete view where this is declared costs nothing.**
        // Reference assignment on the JVM is covariant, so a `NtsViewU8` goes
        // into a parameter or field of this type with no `checkcast` and no
        // conversion, which is the same fact `tests/programs/upcast-to-base` turns
        // on. The middle end spells the round trip back out as
        // `Erase`/`Unerase` because both are one `NtsView *` on the other
        // lanes; here both are one reference and the pair is equally free.
        HirType::Managed(ManagedType::AnyView) => nts_jvm_emitter::descriptor::object(ANY_VIEW),
        // Every `ManagedType` is spelled above, so there is no catch-all here
        // and adding a variant upstream is a compile error rather than a
        // silent refusal. `never` reaching a value position means control got
        // somewhere the type system said it could not.
        HirType::NativePointer(_) | HirType::Never => return None,
    })
}

/// How a value of this type is computed and stored.
#[must_use]
// As in `descriptor`: "no class to name" and "no value at all" are two
// refusals, and one pattern would say they are one.
#[allow(clippy::match_same_arms)]
pub fn kind(ty: &HirType) -> Option<Kind> {
    Some(match ty {
        // Native counting only: no backend on a managed heap makes one.
        HirType::PossiblyUndefined(payload) => {
            return if crate::optional::reference(payload) {
                Some(Kind::Ref)
            } else {
                kind(payload)
            };
        }
        HirType::Managed(ManagedType::Region) => return None,
        HirType::Erased
        | HirType::BigInt
        | HirType::Managed(
            ManagedType::Object(_)
            | ManagedType::Identity
            | ManagedType::String
            | ManagedType::Template
            | ManagedType::BoxedBigInt
            | ManagedType::Symbol
            | ManagedType::Date
            | ManagedType::RegExp
            | ManagedType::Buffer
            | ManagedType::View(_)
            | ManagedType::DataView
            | ManagedType::Array(_)
            | ManagedType::Map(..)
            | ManagedType::Table(..)
            | ManagedType::Set(_)
            | ManagedType::Promise(_),
        ) => Kind::Ref,
        // `Ref` now that there is a class to name. It was `None` on the
        // argument that answering `Ref` would carry the type to `vtype` and
        // refuse there with a worse message -- true while nothing could be
        // spelled, and the reason to fill these three arms together.
        HirType::Managed(ManagedType::AnyView) => Kind::Ref,
        HirType::Int { bits: 64, .. } => Kind::Long,
        // A `boolean` is an `int` everywhere except in a descriptor: there is
        // no narrower computational type on this machine.
        HirType::Bool | HirType::Int { .. } => Kind::Int,
        HirType::Float { bits: 32 } => Kind::Float,
        HirType::Float { .. } => Kind::Double,
        HirType::Void | HirType::NativePointer(_) | HirType::Never => return None,
    })
}

/// The frame entry for a slot holding this type.
#[must_use]
// Third of three: the `AnyView` arm is unreachable and spelled anyway, so that
// teaching `kind` to answer `Ref` for it is a compile error here rather than a
// `VerifyError` at class load. Merging it with the arms that have no value at
// all would remove exactly that.
#[allow(clippy::match_same_arms)]
pub fn vtype(shape: Shape<'_>, ty: &HirType) -> Option<VType> {
    let program = shape.program;
    if let HirType::PossiblyUndefined(payload) = ty {
        return if crate::optional::reference(payload) {
            Some(VType::Object("java/lang/Object".to_owned()))
        } else {
            vtype(shape, payload)
        };
    }
    Some(match kind(ty)? {
        Kind::Int => VType::Integer,
        Kind::Long => VType::Long,
        Kind::Float => VType::Float,
        Kind::Double => VType::Double,
        Kind::Ref => match ty {
            HirType::PossiblyUndefined(_) | HirType::Managed(ManagedType::Identity) => {
                VType::Object("java/lang/Object".to_owned())
            }
            HirType::Managed(ManagedType::Region) => return None,
            HirType::Erased => VType::Object(VALUE.to_owned()),
            HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt) => {
                VType::Object(BIGINT.to_owned())
            }
            // **The same split as `descriptor`'s, and the second place it had
            // to be made.** Leaving `Set` on `MAP` here while `descriptor`
            // answered `NtsSet` produced `VerifyError: Type 'nts/rt/NtsSet' is
            // not assignable to 'nts/rt/NtsMap'` -- a slot whose frame said one
            // class and whose value was the other. Two derivations of one fact,
            // caught by the verifier rather than by a test, which is the free
            // second opinion `-Xverify:all` is in the loop for.
            HirType::Managed(ManagedType::Map(..) | ManagedType::Table(..)) => {
                VType::Object(MAP.to_owned())
            }
            HirType::Managed(ManagedType::Set(_)) => VType::Object(SET.to_owned()),
            HirType::Managed(ManagedType::Promise(_)) => VType::Object(PROMISE.to_owned()),
            HirType::Managed(ManagedType::String) => VType::Object(STRING.to_owned()),
            HirType::Managed(ManagedType::Template) => VType::Object(TEMPLATE.to_owned()),
            HirType::Managed(ManagedType::Array(_)) => {
                nts_jvm_emitter::descriptor::verification_type(&descriptor(shape, ty)?)?
            }
            // The class, not the descriptor: a view is an ordinary object, so
            // this is the `Array`-when-growable case rather than the bare-array
            // one, and passing `Lnts/rt/NtsViewU8;` here is the
            // `ClassFormatError` that arm's comment names.
            HirType::Managed(ManagedType::View(element)) => {
                VType::Object(view_class(element)?.to_owned())
            }
            // The same answer as `descriptor`'s, and it has to be the same or
            // the frame and the field would disagree about a slot.
            HirType::Managed(ManagedType::Object(id)) => {
                VType::Object(object_reference(shape.package, program, *id))
            }
            HirType::Managed(ManagedType::Date) => VType::Object(DATE.to_owned()),
            HirType::Managed(ManagedType::RegExp) => VType::Object(REGEXP.to_owned()),
            HirType::Managed(ManagedType::Symbol) => VType::Object(SYMBOL.to_owned()),
            HirType::Managed(ManagedType::Buffer) => VType::Object(BUFFER.to_owned()),
            HirType::Managed(ManagedType::DataView) => VType::Object(VIEW.to_owned()),
            // The day `kind` learned to answer `Ref` for it, which the arm
            // above anticipated. A frame naming `NtsAnyView` for a slot
            // holding a `NtsViewU8` verifies, because the verifier accepts a
            // subclass where a superclass is named.
            HirType::Managed(ManagedType::AnyView) => VType::Object(ANY_VIEW.to_owned()),
            // **No catch-all**, and the missing one here cost a day of the wrong
            // diagnosis. `descriptor` says of its own last arm that every
            // `ManagedType` is spelled out so adding a variant upstream is a
            // compile error rather than a silent refusal -- and this function,
            // which decides the *same* thing for a local slot, had a `_` that
            // quietly answered `None`. So `ManagedType::Buffer` arrived,
            // `descriptor` was updated, and every function holding a buffer
            // still refused with "a value of unrepresentable type" pointing at
            // a type the backend could by then represent perfectly well.
            //
            // The scalars cannot reach here -- `kind` already answered `Ref` --
            // but they are listed rather than swept up, because a `_` that is
            // unreachable today is the one that catches the next variant.
            HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::Void
            | HirType::NativePointer(_)
            | HirType::Never => return None,
        },
    })
}

/// What to call a type in a refusal, so the message names the construct rather
/// than an internal spelling.
#[must_use]
pub fn describe(ty: &HirType) -> String {
    match ty {
        HirType::Managed(ManagedType::Region) => "a region's handle".to_owned(),
        HirType::Managed(ManagedType::Identity) => "an object identity".to_owned(),
        HirType::PossiblyUndefined(payload) => format!("possibly undefined {}", describe(payload)),
        HirType::Never => "a value of type `never`".to_owned(),
        HirType::NativePointer(name) => format!("a native pointer to {name}"),
        HirType::BigInt => "a bigint".to_owned(),
        HirType::Managed(ManagedType::BoxedBigInt) => "a boxed bigint".to_owned(),
        HirType::Erased => "an erased value".to_owned(),
        HirType::Managed(ManagedType::String) => "a string".to_owned(),
        HirType::Managed(ManagedType::Template) => "an immutable template object".to_owned(),
        HirType::Managed(ManagedType::Symbol) => "a symbol".to_owned(),
        HirType::Managed(ManagedType::Date) => "a date".to_owned(),
        HirType::Managed(ManagedType::RegExp) => "a regular expression".to_owned(),
        HirType::Managed(ManagedType::Buffer) => "an array buffer".to_owned(),
        // Was the refusal string, written once so `grep -c` counted the arms
        // left to fill in; the count is zero and this is a description again.
        // `NtsAnyView` is what the C and LLVM lanes spell as an `NtsView *`
        // whose element kind the descriptor carries -- one class here, and the
        // element type recovered by `instanceof` rather than by reading a
        // descriptor at run time.
        HirType::Managed(ManagedType::AnyView) => "an array buffer view".to_owned(),
        // The element, for the reason the array arm below gives: the refusals
        // this most needs to be readable are the three element types the
        // runtime has and the middle end has not, and "a typed array" three
        // times says nothing about which.
        HirType::Managed(ManagedType::View(element)) => {
            format!("a typed array of {}", short(element))
        }
        HirType::Managed(ManagedType::DataView) => "a data view".to_owned(),
        // The element, because the one message that most needs this is two
        // arrays that differ only in it -- `an array` twice says nothing about
        // why the two would not agree.
        HirType::Managed(ManagedType::Array(element)) => {
            format!("an array of {}", short(element))
        }
        HirType::Managed(ManagedType::Object(_)) => "an object".to_owned(),
        HirType::Managed(ManagedType::Promise(_)) => "a promise".to_owned(),
        HirType::Managed(ManagedType::Map(..)) => "a map".to_owned(),
        HirType::Managed(ManagedType::Table(..)) => "a table".to_owned(),
        HirType::Managed(ManagedType::Set(_)) => "a set".to_owned(),
        HirType::Bool => "a boolean".to_owned(),
        HirType::Void => "nothing".to_owned(),
        HirType::Int { bits, signed } => {
            format!("{}{bits}", if *signed { "an i" } else { "a u" })
        }
        HirType::Float { bits } => format!("an f{bits}"),
    }
}

/// A type's name without the article, for reading inside another name.
fn short(ty: &HirType) -> String {
    match ty {
        HirType::Bool => "bool".to_owned(),
        HirType::Erased => "erased values".to_owned(),
        HirType::Int { bits, signed } => format!("{}{bits}", if *signed { "i" } else { "u" }),
        HirType::Float { bits } => format!("f{bits}"),
        HirType::Managed(ManagedType::String) => "strings".to_owned(),
        other => describe(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_core::hir::Program;

    fn empty() -> Program {
        Program::default()
    }

    #[test]
    fn callable_storage_needs_actual_identity_and_never_supplies_an_entry() {
        use nts_core::hir::{SYNTHETIC_CLOSURES, SignatureFace, class_token, constructor_token};
        use nts_semantic_schema::TypeId;
        let mut program = Program::default();
        let mut layout = Layout {
            types: vec![TypeId(7)],
            name: "Fn__forged".to_owned(),
            fields: Vec::new(),
            methods: std::collections::BTreeMap::new(),
            interfaces: Vec::new(),
            base: None,
        };
        assert!(
            !is_callable_storage(&JvmProgram::new(&program), &layout),
            "a name supplies no function identity"
        );
        program.signature_faces.insert(
            TypeId(7),
            SignatureFace {
                params: Vec::new(),
                returns: Some(HirType::Erased),
            },
        );
        assert!(is_callable_storage(&JvmProgram::new(&program), &layout));
        assert!(is_signature(&JvmProgram::new(&program), &layout));
        assert!(
            !is_callable(&JvmProgram::new(&program), &layout),
            "storage is not an entry"
        );
        layout.types = vec![TypeId(SYNTHETIC_CLOSURES)];
        assert!(is_callable_storage(&JvmProgram::new(&program), &layout));
        assert!(!is_signature(&JvmProgram::new(&program), &layout));
        assert!(!is_callable(&JvmProgram::new(&program), &layout));
        for token in [constructor_token(0), class_token(3)] {
            layout.types = vec![token];
            assert!(
                !is_callable_storage(&JvmProgram::new(&program), &layout),
                "constructor identity is not callback storage"
            );
        }
    }

    /// **`descriptor` and `vtype` must name the same class, and they are two
    /// derivations of that one fact.**
    ///
    /// Splitting `Set` off `NtsMap` meant editing both. Editing only
    /// `descriptor` produced `VerifyError: Type 'nts/rt/NtsSet' is not
    /// assignable to 'nts/rt/NtsMap'` -- a slot whose frame said one class and
    /// whose value was the other, on five examples. The verifier caught it,
    /// which is what `-Xverify:all` is in the loop for, but only for HIR types
    /// some example happens to use.
    ///
    /// So this asserts the agreement directly, over every managed type that
    /// names a runtime class. A reference descriptor is `L<name>;` and a
    /// `VType::Object` carries `<name>`, so the two are one substitution apart.
    #[test]
    fn a_reference_descriptor_and_its_frame_type_name_one_class() {
        let cases = [
            HirType::Erased,
            HirType::BigInt,
            HirType::Managed(ManagedType::String),
            HirType::Managed(ManagedType::Symbol),
            HirType::Managed(ManagedType::Date),
            HirType::Managed(ManagedType::RegExp),
            HirType::Managed(ManagedType::Buffer),
            HirType::Managed(ManagedType::DataView),
            HirType::Managed(ManagedType::Map(
                Box::new(HirType::Managed(ManagedType::String)),
                Box::new(HirType::Erased),
            )),
            HirType::Managed(ManagedType::Table(
                Box::new(HirType::Managed(ManagedType::String)),
                Box::new(HirType::Erased),
            )),
            HirType::Managed(ManagedType::Set(Box::new(HirType::Managed(
                ManagedType::String,
            )))),
            HirType::Managed(ManagedType::Promise(Box::new(HirType::Erased))),
        ];
        for ty in cases {
            let Some(rendered) = descriptor(Shape::of(&JvmProgram::new(&empty())), &ty) else {
                continue;
            };
            let Some(VType::Object(named)) = vtype(Shape::of(&JvmProgram::new(&empty())), &ty)
            else {
                continue;
            };
            assert_eq!(
                rendered,
                format!("L{named};"),
                "`descriptor` and `vtype` disagree about {ty:?}: a frame saying one class and a \
                 value of the other is a VerifyError, and only on the examples that reach it"
            );
        }
    }

    #[test]
    fn a_map_and_a_set_are_different_classes() {
        let string = || Box::new(HirType::Managed(ManagedType::String));
        let map = HirType::Managed(ManagedType::Map(string(), Box::new(HirType::Erased)));
        let set = HirType::Managed(ManagedType::Set(string()));
        // A `Record<string, V>` is `ManagedType::Table` and shares `NtsMap`'s
        // storage deliberately -- that type's own comment calls the pairing the
        // expected shape. `Set` is the one that had to move, so that a `Set`
        // crossing to Java is a `java.util.Set` rather than a `Map` whose values
        // equal its keys.
        let table = HirType::Managed(ManagedType::Table(string(), Box::new(HirType::Erased)));
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &map),
            descriptor(Shape::of(&JvmProgram::new(&empty())), &table)
        );
        assert_ne!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &map),
            descriptor(Shape::of(&JvmProgram::new(&empty())), &set)
        );
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &set).as_deref(),
            Some(SET_DESCRIPTOR)
        );
    }

    #[test]
    fn a_narrow_integer_is_an_int_in_every_vocabulary_but_none() {
        let byte = HirType::Int {
            bits: 8,
            signed: true,
        };
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &byte).as_deref(),
            Some("I")
        );
        assert_eq!(kind(&byte), Some(Kind::Int));
        assert_eq!(
            vtype(Shape::of(&JvmProgram::new(&empty())), &byte),
            Some(VType::Integer)
        );
    }

    #[test]
    fn a_bool_is_an_int_to_compute_and_a_z_to_declare() {
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::Bool).as_deref(),
            Some("Z")
        );
        assert_eq!(kind(&HirType::Bool), Some(Kind::Int));
    }

    #[test]
    fn sixty_four_bits_is_the_only_wide_integer() {
        let long = HirType::Int {
            bits: 64,
            signed: true,
        };
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &long).as_deref(),
            Some("J")
        );
        assert_eq!(kind(&long), Some(Kind::Long));
        assert_eq!(
            vtype(Shape::of(&JvmProgram::new(&empty())), &long),
            Some(VType::Long)
        );
    }

    #[test]
    fn what_this_slice_does_not_represent_says_so() {
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::Never),
            None
        );
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::Void).as_deref(),
            Some("V")
        );
        assert_eq!(kind(&HirType::Void), None, "void has no computational kind");
    }

    /// `V` is a return descriptor and never a field's. A class declaring
    /// `V yielded` is rejected by the classloader rather than by anything here,
    /// so the two spellings are pinned apart where they are decided.
    #[test]
    fn void_is_a_return_descriptor_and_not_a_field_one() {
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::Void).as_deref(),
            Some("V")
        );
        assert_eq!(
            field_descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::Void),
            None,
            "a field may not be declared `V`: JVMS 4.3.2"
        );
        let program = empty();
        let jvm = JvmProgram::new(&program);
        let array_of_void = HirType::Managed(ManagedType::Array(Box::new(HirType::Void)));
        for growth in [
            ArrayGrowth::Fixed,
            ArrayGrowth::Growable,
            ArrayGrowth::Mixed,
        ] {
            let shape = Shape::of(&jvm).array(growth);
            assert_eq!(descriptor(shape, &array_of_void), None);
            assert_eq!(vtype(shape, &array_of_void), None);
        }
        let double = HirType::Float { bits: 64 };
        assert_eq!(
            field_descriptor(Shape::of(&JvmProgram::new(&empty())), &double).as_deref(),
            Some("D"),
            "and everything else is unchanged"
        );
    }

    /// A bigint is a reference on this backend, which is the whole of what
    /// makes it work: there is no 128-bit primitive, so it is a two-field
    /// object and every operation on one is a call.
    ///
    /// Pinned because the alternative that suggests itself -- `BigInteger` --
    /// would be *more* correct than the C lane rather than equal to it. This
    /// compiler's bigint is exactly 128 bits and refuses a literal that does
    /// not fit, so arbitrary precision would disagree with the other backends
    /// on precisely the inputs that matter, and `agrees_with_c` is the oracle
    /// here because node's `BigInt` is not one.
    #[test]
    fn a_bigint_is_a_reference_to_two_longs() {
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &HirType::BigInt).as_deref(),
            Some(BIGINT_DESCRIPTOR)
        );
        assert_eq!(kind(&HirType::BigInt), Some(Kind::Ref));
        assert_eq!(
            vtype(Shape::of(&JvmProgram::new(&empty())), &HirType::BigInt),
            Some(VType::Object(BIGINT.to_owned()))
        );
    }

    /// And so its array is a reference array, bare or growable: without the
    /// `HirType::BigInt` arm in `descriptor_of_element` every `bigint[]` in a
    /// program that grows an array was "a return type with no
    /// representation" (`tests/programs/an-array-of-bigints`).
    #[test]
    fn an_array_of_bigints_is_a_reference_array() {
        let array = HirType::Managed(ManagedType::Array(Box::new(HirType::BigInt)));
        assert_eq!(wrapper(&HirType::BigInt), Some("nts/rt/NtsArrayL"));
        assert_eq!(
            descriptor(Shape::of(&JvmProgram::new(&empty())), &array).as_deref(),
            Some("[Lnts/rt/NtsBigInt;")
        );
    }
}
