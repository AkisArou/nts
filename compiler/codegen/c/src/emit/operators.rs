use super::context::Context;
use super::functions::value_name;
use super::types::{c_type, c_type_of};
use nts_core::hir::{BinOp, Func, HirType, ManagedType, OpKind, UnOp, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;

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
pub(super) fn erased_conversion(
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
                "reference" => read_erased_reference(context, op, *value)?,
                "boolean" => format!("nts_value_boolean({})", value_name(*value)),
                _ => format!("nts_value_number({})", value_name(*value)),
            };
            Ok(format!("{name} = {read};"))
        }
        _ => unreachable!("only the two conversions reach here"),
    }
}

fn read_erased_reference(
    context: &Context<'_>,
    op: &nts_core::hir::Op,
    value: ValueId,
) -> Result<String, Diagnostic> {
    let ty = c_type_of(context.program, &op.ty, &op.origin)?;
    let mut reference = format!("nts_value_reference({})", value_name(value));
    if let Some(slots) = nts_codegen_common::counting::checked_slots(&op.kind, &op.ty) {
        let helper = if slots.recorded_family {
            "nts_array_with_family_slots"
        } else {
            "nts_array_read_as"
        };
        reference = format!(
            "{helper}((NtsArray *){reference}, {}u, {}u, {}u)",
            slots.element, slots.size, slots.holds
        );
    }
    if context.templates && matches!(op.ty, HirType::Managed(ManagedType::Array(_))) {
        Ok(format!("({ty})nts_array_writable((NtsArray *){reference})"))
    } else {
        Ok(format!("({ty}){reference}"))
    }
}

/// The tag and union member an erased value uses for a concrete type.
///
/// `None` for anything this cannot erase yet, which today is every reference:
/// a payload that is sometimes a pointer needs retain and release that switch
/// on the tag, and reference counting that is subtly wrong does not announce
/// itself. Refused by name rather than stored and hoped for.
pub(super) fn erased_tag(ty: &HirType) -> Option<(&'static str, &'static str)> {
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

/// The C spelling of a binary operation.
pub(super) fn binary_text(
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

fn count_leading_zeros(name: &str, operand: ValueId) -> String {
    let bits = value_name(operand);
    // AVX2 widens ctlz to a shift-and-add sequence. Keep the hardware
    // scalar count (which returns 32 for zero) on targets that have it
    // and lack a vector count.
    format!(
        "#if defined(__LZCNT__) && !defined(__AVX512CD__)\n\
         __asm__(\"{{lzcntl %1, %0|lzcnt %0, %1}}\" : \"=r\"({name}) : \"r\"({bits}) : \"cc\");\n\
         #else\n\
         {name} = {bits} == 0 ? 32u : (uint32_t)__builtin_clz({bits});\n\
         #endif"
    )
}

/// The C spelling of a unary operation.
pub(super) fn unary_text(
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
        UnOp::CountLeadingZeros => count_leading_zeros(name, operand),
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
            // The cast truncates by itself.
            if matches!(un, UnOp::Trunc) && matches!(result, HirType::Int { .. }) {
                return Ok(format!(
                    "{name} = ({}){};",
                    c_type(result, origin)?,
                    value_name(operand)
                ));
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
