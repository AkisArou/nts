//! What `typeof` answers, as the runtime numbers it.
//!
//! One table on this side of the boundary. The runtime has its own in
//! `nts_runtime.h` — that copy is unavoidable, since C cannot read this one —
//! but everything in the compiler that needs a tag comes here, so a second
//! answer cannot appear inside the compiler itself.
//!
//! The values are the spellings' order in `NtsTag`, and the spellings are what
//! `typeof` returns. That is not decoration: reading the tag *is* what `typeof`
//! means on an erased value, so a tag and its spelling are one fact and are
//! written down once.

use super::ManagedType;

pub const UNDEFINED: u32 = 0;
pub const BOOLEAN: u32 = 1;
pub const NUMBER: u32 = 2;
pub const STRING: u32 = 3;
/// A closure. `typeof` answers `"function"` for one, so it has a tag of its
/// own — and it sits *below* [`OBJECT`] because "object" is the band
/// [`OBJECT_BAND`] and a function must fall outside it.
pub const FUNCTION: u32 = 4;
/// A symbol. `typeof` answers `"symbol"`, so it sits *below* [`OBJECT`] for the
/// same reason [`FUNCTION`] does — the object band must not admit it — and
/// inside the reference range, because a symbol is one: its
/// identity is the address of an interned cell.
pub const SYMBOL: u32 = 5;
pub const OBJECT: u32 = 6;
/// `null`, which is a different *value* from `undefined` and needs a tag to say
/// so — `null === undefined` is false.
///
/// Adjacent to [`OBJECT`], on purpose: `typeof null` is `"object"`, so the two
/// tags share a spelling and both open [`OBJECT_BAND`].
pub const NULL: u32 = 7;

/// A C library's object in an erased value, one tag per object system in the
/// block 8..15 (`NTS_TAG_IS_HANDLE`): a pointer the runtime counts through
/// what the family registered, and never a managed object. `typeof` answers
/// "object" for one, as GJS does -- the block is above [`OBJECT`] -- which is
/// why it sits above [`NULL`] rather than beside the references.
pub const HANDLE_GOBJECT: u32 = 8;
pub const HANDLE_OBJC: u32 = 9;
pub const HANDLE_COM: u32 = 10;
/// A host's object (`HostClass`). One tag for the family, so one pair: the host
/// registers it, and lowering refuses a program erasing host classes that name
/// two (`check_host_pairs`).
pub const HANDLE_HOST: u32 = 11;
/// An erased `BigInt` payload. `typeof` answers `"bigint"`, so it sits above
/// the handle block, outside [`OBJECT_BAND`]. Every backend erases one: the
/// native runtime boxes the 128-bit value (`NtsBigIntBox`), and the JVM
/// runtime holds its own.
pub const BIGINT: u32 = 16;

/// A pending failure to convert an object to a primitive. The compiled
/// language boundary constructs the corresponding error.
pub const OBJECT_PRIMITIVE_ERROR: u32 = 17;
/// A pending failure to convert a Symbol implicitly to a string.
pub const SYMBOL_TEXT_ERROR: u32 = 18;
/// The tag a counted handle of `family` carries in an erased value, which is
/// its family's place in the block; `None` for a C pointer nothing counts,
/// which no erased value holds, and for a host family, which has no place
/// in the block yet: its pair is the binding's, and an erased value's
/// release would need it at run time. The one answer every backend asks.
#[must_use]
pub fn handle_tag(family: super::native::Family) -> Option<u32> {
    match family {
        super::native::Family::GObject => Some(HANDLE_GOBJECT),
        super::native::Family::Objc => Some(HANDLE_OBJC),
        super::native::Family::Com => Some(HANDLE_COM),
        super::native::Family::Host(_) => Some(HANDLE_HOST),
        super::native::Family::C => None,
    }
}

/// The tag a handle of this type carries **where lowering erases one** --
/// `unknown`, a table's value, a props object's optional field: its family's,
/// whatever the handle's own tag -- an Objective-C protocol value is an
/// Objective-C handle like any other. A C pointer nothing counts has none.
#[must_use]
pub fn erased_handle_tag(pointee: &super::native::Pointee) -> Option<u32> {
    handle_tag(pointee.family()?)
}

/// The first tag of the handle block and the block's size.
pub const HANDLE_BLOCK: u32 = 8;
pub const HANDLE_BLOCK_SIZE: u32 = 8;
const _: () = assert!(
    HANDLE_BLOCK == NULL + 1
        && HANDLE_GOBJECT == HANDLE_BLOCK
        && HANDLE_HOST < HANDLE_BLOCK + HANDLE_BLOCK_SIZE,
    "the handle block follows NULL, and every handle tag is inside it"
);
const _: () = assert!(
    BIGINT >= HANDLE_BLOCK + HANDLE_BLOCK_SIZE,
    "an erased BigInt must not overlap the native handle tag band"
);

/// The tags `typeof` spells `"object"`: [`OBJECT`], [`NULL`] and the handle
/// block, `first <= tag < end`. A closed band rather than `tag >= OBJECT`,
/// because [`BIGINT`] sits above it and answers `"bigint"`.
pub const OBJECT_BAND: TagTest = TagTest::Range {
    first: OBJECT,
    end: HANDLE_BLOCK + HANDLE_BLOCK_SIZE,
};

/// The orderings the numbering above rests on, checked where it is written.
///
/// Both are prose in `nts_runtime.h` and both are load-bearing, and a
/// renumbering that kept every name would satisfy any table comparison while
/// making `typeof f` answer `"object"` in every program. `codegen/jvm` states
/// two of these for its own emitter; these are the table's own, so that a
/// change here fails here.
///
/// Adjacency is the one worth spelling out. `typeof x === "object"` is emitted
/// as a test of [`OBJECT_BAND`], which is only "`OBJECT`, `NULL` or a handle"
/// while nothing else sits between them -- a tag inserted there would answer
/// `"object"` to `typeof` whatever it actually held.
const _: () = assert!(
    NULL == OBJECT + 1,
    "`typeof x === \"object\"` tests OBJECT_BAND, so NULL must be the next tag, then the handle block"
);
const _: () = assert!(
    FUNCTION < OBJECT && FUNCTION >= STRING,
    "a closure answers \"function\", so it is a reference below the object range"
);
/// Ordinary reference tags occupy `STRING ..= OBJECT`. Boxed `BigInt` also owns
/// managed storage but remains a JavaScript primitive, so it has tag 16.
const _: () = assert!(
    STRING < FUNCTION && FUNCTION < SYMBOL && SYMBOL < OBJECT,
    "the reference tags are the contiguous range STRING ..= OBJECT"
);
const _: () = assert!(
    NUMBER < STRING && BOOLEAN < STRING && UNDEFINED < STRING,
    "and every tag whose payload is not a reference falls outside it"
);

/// The tag a reference of this type carries.
///
/// Every object shares one tag: `typeof` answers "object" for a class
/// instance, an array and anything else with a header, and which one it is
/// comes from the header itself — where dispatch and the collector already
/// look.
#[must_use]
pub const fn of_reference(managed: &ManagedType) -> u32 {
    match managed {
        ManagedType::BoxedBigInt => BIGINT,
        ManagedType::String => STRING,
        ManagedType::Object(ty) if super::is_closure_type(*ty) => FUNCTION,
        // A symbol, which this table defined a tag for and then never returned.
        //
        // [`SYMBOL`] is documented four lines up — "`typeof` answers
        // `"symbol"`, so it sits below `OBJECT`" — and `Symbol` appeared
        // nowhere else in this file, so an erased symbol was tagged `OBJECT`.
        //
        // **It was absent and free for as long as nobody asked.** Nothing here
        // reads a compile-time tag to decide what a reference *is*: the C
        // backend asks the descriptor, so `typeof` and `String()` were right on
        // that lane whatever this said. The two things that trust it are the
        // JVM's `Erase`, which chose `ofObject` over `ofTagged` and made
        // `typeof` on an erased symbol answer wrongly, and `lower_settle`
        // below, which supplies a promise's payload tag rather than making the
        // runtime read the header back — so a `Promise<symbol>` carried
        // `OBJECT`. No program in the corpus settles one, which is why a
        // missing arm cost nothing for as long as it did.
        //
        // The JVM lane's listing is the clearest statement of why a wrong tag
        // is worse than one wrong answer. The only live test in the emitted
        // method compares the tag against 5 while the value carries 6, so "is
        // it a symbol" answers no for a value that is one — and then TypeScript
        // narrowing, which is *correct*, excludes the symbol arm and folds
        // `typeof v` to the literal `"string"`. A false premise with sound
        // reasoning on top, and the folded constants make the later answers
        // look like they were never computed at run time at all.
        ManagedType::Symbol => SYMBOL,
        _ => OBJECT,
    }
}

/// The tag a value of this machine type carries once erased.
///
/// The inverse of what `Erase` emits, and it is here rather than beside that
/// emission for the reason the rest of this module exists: one table.
#[must_use]
pub fn of_representation(ty: &super::HirType) -> Option<u32> {
    use super::HirType;
    Some(match ty {
        HirType::Erased | HirType::PossiblyUndefined(_) => return None,
        HirType::BigInt => BIGINT,
        HirType::Bool => BOOLEAN,
        HirType::Managed(managed) => of_reference(managed),
        HirType::Void => UNDEFINED,
        // **A counted handle carries its family's tag**, which is exactly what
        // `Erase` emits for one: the C backend's erase asks
        // [`erased_handle_tag`] and so does the JVM's. This function's own doc
        // calls itself "the inverse of what `Erase` emits", and for a handle it
        // was not -- a `NativePointer` fell to the catch-all below and answered
        // `NUMBER`.
        //
        // What that cost is a **silent wrong answer** on the GObject lane, found
        // by the GTK lane across five of seven Workbench demo ports. Where an
        // `unknown` parameter has one caller and that caller passes a handle, the
        // parameter is re-typed to `native<_GObject>` after lowering -- and the
        // tag test `lower_gobject_instanceof` had already emitted for the erased
        // form was then folded through this table to `const 2`, compared against
        // `HANDLE_GOBJECT`, and so **always false**. `g_type_check_instance_is_a`
        // sits behind that test, so `object instanceof GtkButton` answered `false`
        // for a value that was one, with nothing said. Their four arms are the
        // measurement: the same program with a second call `isButton(1)` keeps the
        // parameter erased and answers correctly, which is why it looked like it
        // depended on what else the program did.
        //
        // `Family::C` keeps the catch-all: `handle_tag`'s own doc says no erased
        // value holds a C pointer, so there is no tag to give and nothing to be
        // the inverse of.
        HirType::NativePointer(pointee) => erased_handle_tag(pointee).unwrap_or(NUMBER),
        _ => NUMBER,
    })
}

/// The tag of an actual prepared representation. A signature face was
/// published from a checker function type and keyed by that representation;
/// it proves a callable payload, not a callback's written signature.
#[must_use]
pub fn of_prepared(program: &super::Program, ty: &super::HirType) -> Option<u32> {
    of_registered(&program.signature_faces, ty)
}

/// The same prepared tag authority with only its immutable face registry
/// borrowed, so a pass can rewrite functions without cloning the registry.
pub(super) fn of_registered(
    faces: &std::collections::BTreeMap<super::TypeId, super::SignatureFace>,
    ty: &super::HirType,
) -> Option<u32> {
    of_registered_with(ty, |face| faces.contains_key(&face))
}

/// During lowering the checker types identify the signature faces that the
/// prepared program will register.
pub(super) fn of_registered_with(
    ty: &super::HirType,
    is_signature_face: impl FnOnce(super::TypeId) -> bool,
) -> Option<u32> {
    match ty {
        super::HirType::Managed(ManagedType::Object(ty))
            if super::is_closure_type(*ty) || is_signature_face(*ty) =>
        {
            Some(FUNCTION)
        }
        _ => of_representation(ty),
    }
}

/// Whether an erased value of this representation holds a **reference** in its
/// payload -- and so whether a zero payload is an *absence* rather than a value.
///
/// [`super::Absent`] is about a null pointer. A `double` erases to a number
/// whatever union the source type was written as, and a `bool` to a boolean:
/// zero bits are `+0` and `false`, both of them values a program holds. Only a
/// reference's payload can be missing.
///
/// **Three backends were answering this separately and one of them got it
/// wrong.** The C emitter asks `erased_tag`'s payload field, the JVM emitter
/// matches `HirType::Managed(_)`, and the LLVM emitter asked nothing at all: it
/// emitted `icmp eq i64 <payload>, 0` for *every* erase carrying an absence, so
/// the constant `0` was tagged `undefined` and `let zero: number | undefined =
/// 0; zero ??= 5` settled on 5 at module scope -- on that lane only, with C and
/// the JVM correct, and 54 cases of `a-narrowed-module-scope-global` disagreeing
/// with node for a day behind a floor with eleven of slack.
///
/// So the question is asked here, of the table that defines the reference range,
/// and the answer is imposed on the IR: lowering cannot record an absence for a
/// representation that has no room for one, and `verify` refuses a program that
/// does. A backend then has nothing left to get wrong.
#[must_use]
pub fn payload_is_a_reference(ty: &super::HirType) -> bool {
    of_representation(ty).is_some_and(|tag| (STRING..=OBJECT).contains(&tag))
        || matches!(ty, super::HirType::Managed(ManagedType::BoxedBigInt))
}

/// What `typeof` answers for a value carrying exactly `tag`: the inverse of
/// [`of_spelling`] for the tags that name one spelling. `None` for a handle,
/// whose family the runtime spells.
#[must_use]
pub const fn spelling(tag: u32) -> Option<&'static str> {
    match tag {
        UNDEFINED => Some("undefined"),
        BOOLEAN => Some("boolean"),
        NUMBER => Some("number"),
        STRING => Some("string"),
        FUNCTION => Some("function"),
        SYMBOL => Some("symbol"),
        OBJECT | NULL => Some("object"),
        BIGINT => Some("bigint"),
        _ => None,
    }
}

/// The tag a `typeof` comparison against this literal is asking about.
///
/// `None` for a spelling no tag can produce. Such a comparison is *not*
/// rewritten: left alone it compares a string the runtime never returns and is
/// correctly false, where folding it to a tag would be inventing one.
///
/// `"bigint"` was that spelling until [`BIGINT`] existed, and `"symbol"` was in
/// that sentence and should not have been -- `NTS_TAG_SYMBOL`
/// exists -- so the comparison was correct and allocated a string per test.
#[must_use]
pub fn of_spelling(text: &str) -> Option<TagTest> {
    match text {
        "undefined" => Some(TagTest::Is(UNDEFINED)),
        "boolean" => Some(TagTest::Is(BOOLEAN)),
        "number" => Some(TagTest::Is(NUMBER)),
        "string" => Some(TagTest::Is(STRING)),
        // A band, because `typeof null` is `"object"` as well, and so is a
        // handle's.
        "object" => Some(OBJECT_BAND),
        "bigint" => Some(TagTest::Is(BIGINT)),
        // A closure carries its own tag, so this is answerable now. It used to
        // be left alone deliberately -- comparing against a spelling no tag
        // could produce is correctly false -- and that stopped being true the
        // moment a function became a value something could erase.
        "function" => Some(TagTest::Is(FUNCTION)),
        // And a symbol, for exactly the same reason and one stale comment
        // later: `NTS_TAG_SYMBOL` exists, the C backend's `erased_tag` has
        // mapped it since it was added, and only the two lists in `lower` had
        // not learned. Left alone this compared a string the runtime *does*
        // return, so it was correct and allocated one per test.
        "symbol" => Some(TagTest::Is(SYMBOL)),
        _ => None,
    }
}

/// What a `typeof` comparison against a spelling actually tests.
///
/// Every spelling but one names a single tag. `"object"` names a band — a
/// reference's, `null`'s and each handle family's — numbered contiguously so
/// the test is two comparisons rather than a disjunction over every tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTest {
    /// Exactly this tag.
    Is(u32),
    /// `first <= tag < end`.
    Range { first: u32, end: u32 },
}

/// Rewrite `typeof v === "number"` into an integer compare, and report how
/// many.
///
/// Lowering emits `typeof` on an erased value as `TagOf` followed by
/// `nts_tag_name`, which **allocates a string**, and then compares strings.
/// Almost every use in real code compares against a literal, so the allocation
/// is on the common path.
///
/// A peephole rather than a special case inside lowering, for one reason: doing
/// it there means matching on the *parent* of the `typeof` expression while
/// lowering it, and the shape of that parent is not lowering's business. Here
/// the pattern is already in the IR and says exactly what it is.
///
/// The comparison is left alone when the literal is a spelling no tag can
/// produce, because it is then correctly false against a string the runtime
/// never returns, and rewriting it would mean inventing a tag.
pub fn fold_comparisons(func: &mut super::Func) -> usize {
    use super::{BinOp, Callee, OpKind};

    let tag_of =
        |func: &super::Func, value: super::ValueId| match &func.values[value.0 as usize].kind {
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_tag_name" && args.len() == 1 => {
                // Through the conversion the external call convention inserts:
                // `nts_tag_name` takes a double like every runtime call, so the
                // `u32` tag is widened on the way in. Comparing the widened value
                // would be correct and would keep the conversion alive; the tag
                // itself is what the comparison is about.
                match &func.values[args[0].0 as usize].kind {
                    OpKind::Convert(inner) => Some(*inner),
                    _ => Some(args[0]),
                }
            }
            _ => None,
        };
    let spelling =
        |func: &super::Func, value: super::ValueId| match &func.values[value.0 as usize].kind {
            OpKind::ConstString(text) => text.as_utf8().and_then(of_spelling),
            _ => None,
        };

    let mut folded = 0;
    for index in 0..func.values.len() {
        let OpKind::Binary { op, lhs, rhs } = func.values[index].kind else {
            continue;
        };
        if !matches!(op, BinOp::Eq | BinOp::Ne) {
            continue;
        }
        // Either order: `typeof v === "number"` and `"number" === typeof v`
        // are the same comparison and the second is legal TypeScript.
        let Some((tag, wanted)) = tag_of(func, lhs)
            .zip(spelling(func, rhs))
            .or_else(|| tag_of(func, rhs).zip(spelling(func, lhs)))
        else {
            continue;
        };

        let wanted = match wanted {
            TagTest::Is(tag) => tag,
            TagTest::Range { first, end } => {
                fold_range(func, index, tag, first, end, op == BinOp::Ne);
                folded += 1;
                continue;
            }
        };

        let origin = func.values[index].origin.clone();
        let constant = super::ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
        let ty = func.values[tag.0 as usize].ty.clone();
        func.values.push(super::Op {
            kind: OpKind::ConstInt(i128::from(wanted)),
            ty,
            origin: origin.clone(),
        });
        // The constant is defined after every existing value, so it has to be
        // *placed* before the comparison that reads it. The block holding the
        // comparison is the only one it can go in.
        for block in &mut func.blocks {
            if let Some(at) = block.ops.iter().position(|v| v.0 as usize == index) {
                block.ops.insert(at, constant);
                break;
            }
        }
        func.values[index].kind = OpKind::Binary {
            op,
            lhs: tag,
            rhs: constant,
        };
        folded += 1;
    }
    folded
}

/// Replace the comparison at `index` with `first <= tag < end`, or with its
/// complement when `negate`: `typeof x !== "object"` is `tag < first || tag >=
/// end`, not a range test with the operands kept.
///
/// The two halves are joined as integers because HIR has no boolean `and`;
/// both are single compares on a `u32` every backend already emits, and clang
/// folds the pair back into one unsigned range check.
fn fold_range(
    func: &mut super::Func,
    index: usize,
    tag: super::ValueId,
    first: u32,
    end: u32,
    negate: bool,
) {
    use super::{BinOp, HirType, OpKind, ValueId};
    let origin = func.values[index].origin.clone();
    let tag_type = func.values[tag.0 as usize].ty.clone();
    let mut made = Vec::with_capacity(7);
    let mut push = |kind, ty| {
        let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
        func.values.push(super::Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        made.push(id);
        id
    };
    let low = push(OpKind::ConstInt(i128::from(first)), tag_type.clone());
    let high = push(OpKind::ConstInt(i128::from(end)), tag_type);
    let (above, below, join) = if negate {
        (BinOp::Lt, BinOp::Ge, BinOp::BitOr)
    } else {
        (BinOp::Ge, BinOp::Lt, BinOp::BitAnd)
    };
    let lower = push(
        OpKind::Binary {
            op: above,
            lhs: tag,
            rhs: low,
        },
        HirType::Bool,
    );
    let upper = push(
        OpKind::Binary {
            op: below,
            lhs: tag,
            rhs: high,
        },
        HirType::Bool,
    );
    let integer = HirType::Int {
        bits: 32,
        signed: true,
    };
    let lower = push(OpKind::Convert(lower), integer.clone());
    let upper = push(OpKind::Convert(upper), integer.clone());
    let joined = push(
        OpKind::Binary {
            op: join,
            lhs: lower,
            rhs: upper,
        },
        integer,
    );
    // Every new value is defined after the existing ones, so each has to be
    // *placed* before the comparison it now feeds, in the block holding it.
    for block in &mut func.blocks {
        if let Some(at) = block.ops.iter().position(|v| v.0 as usize == index) {
            block.ops.splice(at..at, made);
            break;
        }
    }
    func.values[index].kind = OpKind::Convert(joined);
}

#[cfg(test)]
mod representation {
    use super::super::native::{Family, Handle, Pointee};
    use super::{FUNCTION, OBJECT, handle_tag, of_reference, of_representation};
    use crate::hir::HirType;

    fn handle(family: Family) -> HirType {
        HirType::NativePointer(Pointee::Opaque(Handle {
            tag: "_Anything".to_owned(),
            ancestors: Vec::new(),
            family,
            interface: false,
            spelling: crate::hir::native::Spelling::Tag,
        }))
    }

    /// **The inverse claim, for every family.**
    ///
    /// [`of_representation`]'s doc says it is "the inverse of what `Erase`
    /// emits", and `Erase` asks [`super::erased_handle_tag`] for a handle in
    /// every backend. The two disagreed for all three counted families: a
    /// handle answered `NUMBER` here, so a folded tag test compared 2 against
    /// its family's tag and was always false, and `instanceof` on a `GObject`
    /// received from a binding answered `false` silently.
    ///
    /// Written over the families rather than over one of them because the arm
    /// that was missing was missing for all three, and a test naming `GObject`
    /// alone would have let the next one through.
    #[test]
    fn a_provided_errors_instance_is_an_object_and_its_class_a_function() {
        // `typeof new RangeError()` and `typeof RangeError`: the instance and the
        // class used as a value, both in the provided classes' bands above
        // `SYNTHETIC_CLOSURES`, and only the class is a function.
        use crate::hir::{ManagedType, constructor_token, provided_error_type};
        assert_eq!(
            of_reference(&ManagedType::Object(provided_error_type(0))),
            OBJECT
        );
        assert_eq!(
            of_reference(&ManagedType::Object(constructor_token(0))),
            FUNCTION
        );
    }

    #[test]
    fn prepared_function_faces_keep_their_callable_tag() {
        use crate::hir::{ManagedType, Program, SignatureFace, TypeId};
        let mut program = Program::default();
        let callable = TypeId(41);
        let plain = TypeId(42);
        program.signature_faces.insert(
            callable,
            SignatureFace {
                params: Vec::new(),
                returns: Some(HirType::Bool),
            },
        );
        assert_eq!(
            super::of_prepared(&program, &HirType::Managed(ManagedType::Object(callable))),
            Some(FUNCTION)
        );
        assert_eq!(
            super::of_prepared(&program, &HirType::Managed(ManagedType::Object(plain))),
            Some(OBJECT)
        );
        assert_eq!(
            of_representation(&HirType::Managed(ManagedType::Object(callable))),
            Some(OBJECT)
        );
    }

    #[test]
    fn a_handles_representation_tag_is_its_familys() {
        for family in [Family::GObject, Family::Objc, Family::Com] {
            let wanted = handle_tag(family).expect("a counted family has a tag");
            assert_eq!(
                of_representation(&handle(family)),
                Some(wanted),
                "{family:?} erases with {wanted} and this table must say so",
            );
        }
    }

    /// And the boundary: a plain C pointer has no tag, because no erased value
    /// holds one. The catch-all is what it keeps.
    #[test]
    fn a_c_pointer_has_no_family_tag_to_give() {
        assert_eq!(handle_tag(Family::C), None);
        assert_eq!(of_representation(&handle(Family::C)), Some(super::NUMBER));
    }

    /// A host family has one tag whatever its pair: the pair is the host's to
    /// register, and lowering keeps a program to one (`check_host_pairs`).
    #[test]
    fn a_host_handle_has_the_host_tag() {
        let host = Family::Host(crate::hir::native::HostFamily::of(
            "host_retain",
            "host_release",
        ));
        assert_eq!(handle_tag(host), Some(super::HANDLE_HOST));
        assert_eq!(of_representation(&handle(host)), Some(super::HANDLE_HOST));
    }
}
