use super::context::Emission;
use nts_codegen_common::publication::object_type_name;
use nts_core::hir::{HirType, ManagedType};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;

/// The C spelling of a type, including the object types this program declares.
///
/// **An object type with no layout is an opaque pointer.** The program lays a
/// type out where it reads a member through it, so a value of one laid out
/// nowhere is only taken, retained, released or handed on: every managed object
/// is one pointer, and a release goes by the object's own header. Reading
/// through it still asks `layout_of`, which refuses it by name. LLVM's `ty_of`
/// and the JVM's `descriptor` answer the same.
pub(super) fn c_type_of(
    program: &Emission<'_>,
    ty: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    if let HirType::NativePointer(name) = ty {
        return Ok(name.pointer_type());
    }
    if let HirType::Managed(ManagedType::Object(id)) = ty {
        return Ok(program.layout(*id).map_or_else(
            || "void *".to_owned(),
            |layout| format!("{} *", object_type_name(layout)),
        ));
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
pub(super) fn return_c_type(
    program: &Emission<'_>,
    ty: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    if matches!(ty, HirType::Never) {
        return Ok("void".to_owned());
    }
    c_type_of(program, ty, origin)
}

pub(super) fn c_type(ty: &HirType, origin: &Origin) -> Result<&'static str, Diagnostic> {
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
        HirType::Managed(ManagedType::Identity | ManagedType::Region) => "NtsHeader *",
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
