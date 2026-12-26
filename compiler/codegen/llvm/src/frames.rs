//! Declarations and census lifetimes for the frame storage this emitter owns.

use super::{
    Diagnostic, Emission, Func, HirType, OpKind, Operand, Platform, Site, ValueId, name,
    object_placement, runtime_call, string_frame_bytes,
};
use nts_codegen_common::string_concat::ColdCopies;
use nts_core::hir::layout;
use std::fmt::Write as _;

/// One `alloca` this emitter places, and in a census build the hooks that
/// count it for as long as it is live. Every `alloca` the backend emits comes
/// from here or, for a scalar the optimizer promotes, from [`register`]; the
/// census auditor (`tooling/bench/census-frames.ts`) rejects any other.
pub(super) struct Slot {
    name: String,
    storage: String,
    bytes: String,
    site: Option<u32>,
}

impl Slot {
    fn new(name: String, ty: &str, align: u32, bytes: String, site: Option<u32>) -> Self {
        Self {
            name,
            storage: format!("{ty}, align {align}"),
            bytes,
            site,
        }
    }

    fn counted_type(name: String, ty: &str, site: Option<u32>) -> Self {
        Self::new(name, ty, 8, size_of(ty), site)
    }

    /// Storage of type `ty`, spelled as the `alloca` spells it, with the
    /// alignment it states, if any: an ABI copy, scratch or record that a
    /// call or entry needs and no census site owns. A census build counts it
    /// as unattributed frame storage.
    pub(super) fn abi(name: impl Into<String>, ty: &str, align: Option<u32>, census: bool) -> Self {
        Self {
            name: name.into(),
            storage: align.map_or_else(|| ty.to_owned(), |align| format!("{ty}, align {align}")),
            bytes: size_of(ty),
            site: census.then_some(0),
        }
    }

    pub(super) fn string_fragment(name: String, census: bool) -> Self {
        let bytes = layout::STRING_FRAGMENT_BYTES;
        Self::new(
            name,
            &format!("[{bytes} x i8]"),
            layout::POINTER,
            bytes.to_string(),
            census.then_some(0),
        )
    }

    pub(super) fn task(value: ValueId, census: bool) -> Self {
        Self::counted_type(
            format!("{}.task", name(value)),
            "%struct.NtsTask",
            census.then_some(0),
        )
    }

    /// The `alloca` and, in a census build, the hook that enters it, on the
    /// line after it.
    pub(super) fn declaration(
        &self,
        site: Site<'_>,
        platform: Platform,
    ) -> Result<Vec<String>, Diagnostic> {
        let mut lines = vec![format!("{} = alloca {}", self.name, self.storage)];
        lines.extend(self.hook(site, platform, true)?);
        Ok(lines)
    }

    pub(super) fn declare(
        &self,
        func: &Func,
        platform: Platform,
        lines: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        lines.extend(self.declaration(Site::function(func), platform)?);
        Ok(())
    }

    pub(super) fn release(
        &self,
        func: &Func,
        platform: Platform,
    ) -> Result<Option<String>, Diagnostic> {
        self.leave(Site::function(func), platform)
    }

    /// The hook that leaves the slot, before a `ret` of the function that
    /// declared it; nothing outside a census build.
    pub(super) fn leave(
        &self,
        site: Site<'_>,
        platform: Platform,
    ) -> Result<Option<String>, Diagnostic> {
        self.hook(site, platform, false)
    }

    fn hook(
        &self,
        site: Site<'_>,
        platform: Platform,
        entering: bool,
    ) -> Result<Option<String>, Diagnostic> {
        self.site
            .map(|census| {
                runtime_call::call(
                    site,
                    platform,
                    "nts_census_frame",
                    &[
                        Operand::new("ptr", self.name.clone()),
                        Operand::new("i32", census.to_string()),
                        Operand::new("i64", self.bytes.clone()),
                        Operand::new("i32", u32::from(entering).to_string()),
                    ],
                )
            })
            .transpose()
    }
}

/// The frame-slot owner of one function this emitter defines: every slot the
/// function's lowering asks for, declared with its census hook where it is
/// asked for, and left at each of the function's returns.
pub(super) struct Frame<'a> {
    site: Site<'a>,
    platform: Platform,
    census: bool,
    slots: Vec<Slot>,
}

impl<'a> Frame<'a> {
    pub(super) fn new(site: Site<'a>, platform: Platform, census: bool) -> Self {
        Self {
            site,
            platform,
            census,
            slots: Vec::new(),
        }
    }

    /// Declare `slot` for the whole activation: its `alloca` and entering
    /// hook, which the caller places in the entry block.
    pub(super) fn hold(&mut self, slot: Slot) -> Result<Vec<String>, Diagnostic> {
        let lines = slot.declaration(self.site, self.platform)?;
        self.slots.push(slot);
        Ok(lines)
    }

    /// ABI storage of type `ty`, spelled as its `alloca` spells it (see
    /// [`Slot::abi`]), for the whole activation.
    pub(super) fn abi(
        &mut self,
        name: impl Into<String>,
        ty: &str,
        align: Option<u32>,
    ) -> Result<Vec<String>, Diagnostic> {
        self.hold(Slot::abi(name, ty, align, self.census))
    }

    /// The hooks that leave every slot, before one of the function's `ret`s.
    pub(super) fn leave(&self) -> Result<Vec<String>, Diagnostic> {
        self.slots
            .iter()
            .map(|slot| slot.leave(self.site, self.platform))
            .filter_map(Result::transpose)
            .collect()
    }
}

/// A synthesized function's lines as body text, each indented on its own line.
pub(super) fn indented(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        let _ = writeln!(text, "  {line}");
    }
    text
}

/// The same lines, each begun on a new line, for text a `writeln!` ends.
pub(super) fn continued(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        let _ = write!(text, "\n  {line}");
    }
    text
}

/// The census's byte count for an `alloca` of `ty`: the literal for a byte
/// array, otherwise LLVM's own size of the type as spelled. The auditor ties
/// the two textually, with no layout arithmetic of its own.
fn size_of(ty: &str) -> String {
    ty.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(" x i8]"))
        .filter(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
        .map_or_else(
            || format!("ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"),
            str::to_owned,
        )
}

/// A scalar variable a hand-written helper keeps in memory only until the
/// optimizer promotes it: never storage, so never hooked. The census auditor
/// accepts it only while every use is a whole load or store of `ty`.
pub(super) fn register(name: &str, ty: &str, align: u32) -> String {
    format!("{name} = alloca {ty}, align {align}")
}

pub(super) fn prologue(program: &Emission<'_>, func: &Func, cold_copies: &ColdCopies) -> Vec<Slot> {
    // The value arena keeps pruned operations. Preserve the ordinary
    // emission's declarations, and measure only block-held storage.
    let held = program.census.map(|_| {
        func.blocks
            .iter()
            .flat_map(|block| block.ops.iter().copied())
            .collect::<std::collections::HashSet<_>>()
    });
    func.values
        .iter()
        .enumerate()
        .filter_map(|(at, op)| {
            let value = ValueId(u32::try_from(at).unwrap_or(0));
            if held.as_ref().is_some_and(|held| !held.contains(&value)) {
                return None;
            }
            let result_site = || {
                program
                    .census
                    .map(|census| census.operation(func, value).result)
            };
            let (bytes, align) = match op.kind {
                OpKind::Call {
                    frame: Some(units), ..
                } => (string_frame_bytes(units), layout::POINTER),
                // An int32's text is scalars (`concat::int32`), in no slot.
                OpKind::StringFragment {
                    format: nts_core::hir::StringFormat::Int32(_),
                    ..
                } => return None,
                OpKind::StringFragment { .. } => {
                    return (!cold_copies.moved(value))
                        .then(|| Slot::string_fragment(name(value), program.census.is_some()));
                }
                OpKind::NativeBlock { .. } => {
                    return Some(Slot::counted_type(
                        format!("{}.block", name(value)),
                        "%nts.block",
                        program.census.map(|_| 0),
                    ));
                }
                // One slot per reaction site, reused when a loop subscribes
                // more reactions.
                OpKind::PromiseSubscribe { .. } => {
                    return Some(Slot::task(value, program.census.is_some()));
                }
                OpKind::ObjectNew { frame: true } => {
                    let placed = object_placement(program, &op.ty)?;
                    (u64::from(placed.size), placed.align)
                }
                _ => return None,
            };
            Some(Slot::new(
                format!("{}.frame", name(value)),
                &format!("i8, i64 {bytes}"),
                align,
                bytes.to_string(),
                result_site(),
            ))
        })
        .collect()
}

pub(super) fn native_storage(program: &Emission<'_>, func: &Func, platform: Platform) -> Vec<Slot> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&value| {
            let op = func.value(value);
            let OpKind::NativeLocal { count } = op.kind else {
                return None;
            };
            let HirType::NativePointer(element) = &op.ty else {
                return None;
            };
            let shape = layout::native_shape(element, platform.abi)?;
            let bytes = shape.size * count;
            Some(Slot::new(
                name(value),
                &format!("[{bytes} x i8]"),
                shape.align,
                bytes.to_string(),
                program.census.map(|_| 0),
            ))
        })
        .collect()
}
