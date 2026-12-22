use super::context::Context;
use super::descriptors::descriptor_for;
use super::functions::value_name;
use super::layouts::layout_of;
use super::operators::erased_tag;
use super::types::c_type_of;
use nts_codegen_common::CodeWriter;
use nts_codegen_common::symbols::c_member;
#[cfg(doc)]
use nts_core::hir::OpKind;
use nts_core::hir::{Func, HirType, ValueId};
use nts_diagnostics::Diagnostic;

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
pub(super) fn open_field_chain(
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

pub(super) fn shared_field_load(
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
pub(super) fn slot_load(place: String, erased: bool) -> String {
    if erased {
        format!("nts_value_load(&{place})")
    } else {
        place
    }
}

pub(super) fn field_load(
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

pub(super) fn c_member_at(layout: &nts_core::hir::Layout, at: usize) -> String {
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

pub(super) fn field_store(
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
pub(super) fn upcast(
    func: &Func,
    context: &Context<'_>,
    wanted: &HirType,
    value: ValueId,
) -> String {
    let actual = &func.values[value.0 as usize].ty;
    if !wanted.is_managed() || wanted == actual || context.same_object_type(wanted, actual) {
        return String::new();
    }
    let origin = &func.values[value.0 as usize].origin;
    c_type_of(context.program, wanted, origin)
        .map_or_else(|_| String::new(), |ty| format!("({ty})"))
}
