//! Declarations and census lifetimes for the frame storage this emitter owns.

use super::{
    Diagnostic, Emission, Func, HirType, OpKind, Operand, Platform, Site, ValueId, name,
    object_placement, runtime_call, string_frame_bytes,
};
use nts_core::hir::layout;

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
        Self::new(
            name,
            ty,
            8,
            format!("ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"),
            site,
        )
    }

    pub(super) fn task(value: ValueId, census: bool) -> Self {
        Self::counted_type(
            format!("{}.task", name(value)),
            "%struct.NtsTask",
            census.then_some(0),
        )
    }

    pub(super) fn declare(
        &self,
        func: &Func,
        platform: Platform,
        lines: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        lines.push(format!("{} = alloca {}", self.name, self.storage));
        lines.extend(self.hook(func, platform, true)?);
        Ok(())
    }

    pub(super) fn release(
        &self,
        func: &Func,
        platform: Platform,
    ) -> Result<Option<String>, Diagnostic> {
        self.hook(func, platform, false)
    }

    fn hook(
        &self,
        func: &Func,
        platform: Platform,
        entering: bool,
    ) -> Result<Option<String>, Diagnostic> {
        self.site
            .map(|site| {
                runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_census_frame",
                    &[
                        Operand::new("ptr", self.name.clone()),
                        Operand::new("i32", site.to_string()),
                        Operand::new("i64", self.bytes.clone()),
                        Operand::new("i32", u32::from(entering).to_string()),
                    ],
                )
            })
            .transpose()
    }
}

pub(super) fn prologue(program: &Emission<'_>, func: &Func) -> Vec<Slot> {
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
                OpKind::StringFragment { .. } => {
                    let bytes = layout::STRING_FRAGMENT_BYTES;
                    return Some(Slot::new(
                        name(value),
                        &format!("[{bytes} x i8]"),
                        layout::POINTER,
                        bytes.to_string(),
                        program.census.map(|_| 0),
                    ));
                }
                OpKind::ConcatParts(ref parts) => {
                    let bytes = u64::from(layout::STRING_PART_BYTES) * parts.len() as u64;
                    return Some(Slot::new(
                        format!("{}.frame", name(value)),
                        &format!("i8, i64 {bytes}"),
                        layout::POINTER,
                        bytes.to_string(),
                        program.census.map(|_| 0),
                    ));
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
