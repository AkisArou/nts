//! Typed LLVM builders for the shared literal construction plan.

use super::{Emission, Operand, Platform, Site, array_descriptor, array_element, global, ty_of};
use nts_core::hir::layout::ELEMENTS_OFFSET;
use nts_core::hir::literal_data::{Array, Item, NumberData, Plan, Record, TreePlan};
use nts_core::hir::{Func, HirType, ManagedType, ValueId};
use nts_diagnostics::Diagnostic;
use std::fmt::Write as _;

pub(super) fn symbol(program: &Emission<'_>, func: &Func, root: ValueId) -> String {
    global(&identifier(program, func, root))
}

fn identifier(program: &Emission<'_>, func: &Func, root: ValueId) -> String {
    format!(
        "__nts_literal_{}_{}",
        program.source_symbols.function(&func.name),
        root.0,
    )
}

pub(super) fn builder(
    out: &mut String,
    program: &Emission<'_>,
    func: &Func,
    platform: Platform,
    plan: &Plan,
) -> Result<(), Diagnostic> {
    let identifier = identifier(program, func, plan.root);
    let name = global(&identifier);
    let data = global(&format!("{identifier}.data"));
    if !plan.data.is_empty() {
        blob(out, &data, &plan.data);
    }
    let _ = writeln!(
        out,
        "define internal ptr {name}() noinline nounwind {{\nentry:"
    );
    if !plan.data.is_empty() {
        let _ = writeln!(
            out,
            "  %cursor = alloca ptr\n  store ptr {data}, ptr %cursor"
        );
    }
    let mut body = Builder {
        out,
        program,
        func,
        platform,
    };
    body.array(&plan.array, "entry")?;
    let _ = writeln!(body.out, "  ret ptr %a{}\n}}\n", plan.array.sample.0);
    Ok(())
}

fn blob(out: &mut String, data: &str, bytes: &[u8]) {
    let _ = write!(
        out,
        "{data} = private unnamed_addr constant [{} x i8] c\"",
        bytes.len()
    );
    for &byte in bytes {
        match byte {
            b'"' | b'\\' | 0..=31 | 127..=255 => {
                let _ = write!(out, "\\{byte:02X}");
            }
            _ => out.push(char::from(byte)),
        }
    }
    out.push_str("\"\n");
}

fn tree_symbol(program: &Emission<'_>, func: &Func, root: ValueId, suffix: &str) -> String {
    global(&format!("{}.{suffix}", identifier(program, func, root)))
}

pub(super) fn tree(
    out: &mut String,
    program: &Emission<'_>,
    func: &Func,
    pool: &super::LiteralPool,
    plan: &TreePlan,
) -> Result<(), Diagnostic> {
    let symbol = |suffix| tree_symbol(program, func, plan.root, suffix);
    blob(out, &symbol("data"), &plan.data);
    table(
        out,
        &symbol("strings"),
        "ptr",
        plan.strings
            .iter()
            .map(|text| format!("@nts_str_{}", pool.string(text))),
    );
    let descriptors = plan
        .descriptors
        .iter()
        .map(|&sample| {
            Ok(match &func.value(sample).ty {
                HirType::Managed(ManagedType::Object(id)) => {
                    let layout = program
                        .source
                        .layout(*id)
                        .ok_or_else(|| super::refuse(func, "a literal object with no layout"))?;
                    format!(
                        "@nts_desc_{}",
                        super::descriptor_for(program, layout, Some(*id))
                    )
                }
                _ => array_descriptor(program, &program.cycle_graph, array_element(func, sample)?),
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    table(out, &symbol("descriptors"), "ptr", descriptors.into_iter());
    table(out, &symbol("keys"), "i32", plan.keys.iter());
    Ok(())
}

fn table(
    out: &mut String,
    symbol: &str,
    ty: &str,
    values: impl ExactSizeIterator<Item = impl std::fmt::Display>,
) {
    if values.len() == 0 {
        return;
    }
    let _ = write!(
        out,
        "{symbol} = private unnamed_addr constant [{} x {ty}] [",
        values.len()
    );
    for (index, value) in values.enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{ty} {value}");
    }
    out.push_str("]\n");
}

pub(super) fn construct(
    program: &Emission<'_>,
    func: &Func,
    platform: Platform,
    plan: &TreePlan,
) -> Result<String, Diagnostic> {
    let pointer = |suffix, present| {
        Operand::new(
            "ptr",
            if present {
                tree_symbol(program, func, plan.root, suffix)
            } else {
                "null".to_owned()
            },
        )
    };
    super::runtime_call::call(
        Site::function(func),
        platform,
        "nts_literal_tree",
        &[
            pointer("data", true),
            pointer("strings", !plan.strings.is_empty()),
            pointer("descriptors", !plan.descriptors.is_empty()),
            pointer("keys", !plan.keys.is_empty()),
        ],
    )
}

struct Builder<'a, 'p> {
    out: &'a mut String,
    program: &'a Emission<'p>,
    func: &'a Func,
    platform: Platform,
}

impl Builder<'_, '_> {
    fn array(&mut self, plan: &Array, from: &str) -> Result<String, Diagnostic> {
        let branch = format!("a{}", plan.sample.0);
        let array = format!("%{branch}");
        let length = self.length(plan.fixed_length, &branch);
        let destination = array_element(self.func, plan.sample)?;
        let descriptor = array_descriptor(self.program, &self.program.cycle_graph, destination);
        let allocate = super::runtime_call::call(
            Site::function(self.func),
            self.platform,
            "nts_array_new",
            &[
                Operand::new("ptr", descriptor),
                Operand::new("double", length),
            ],
        )?;
        let _ = writeln!(self.out, "  {array} = {allocate}");
        let Some(item) = &plan.item else {
            return Ok(from.to_owned());
        };
        let element = ty_of(destination, self.func)?;
        let _ = writeln!(
            self.out,
            "  {array}.slot = getelementptr i8, ptr {array}, i64 {ELEMENTS_OFFSET}\n  \
             {array}.items = load ptr, ptr {array}.slot\n  \
             br label %{branch}.head\n{branch}.head:\n  \
             {array}.i = phi i64 [0, %{from}], [{array}.i.next, %{branch}.next]\n  \
             {array}.more = icmp ult i64 {array}.i, {}\n  \
             br i1 {array}.more, label %{branch}.item, label %{branch}.end\n{branch}.item:",
            plan.fixed_length
                .map_or_else(|| format!("{array}.count"), |length| length.to_string())
        );
        let (value, _) = self.item(item, &format!("{branch}.item"), destination)?;
        let _ = writeln!(
            self.out,
            "  {array}.at = getelementptr inbounds {element}, ptr {array}.items, i64 {array}.i\n  \
             store {element} {value}, ptr {array}.at\n  \
             br label %{branch}.next\n{branch}.next:\n  \
             {array}.i.next = add nuw i64 {array}.i, 1\n  \
             br label %{branch}.head\n{branch}.end:"
        );
        Ok(format!("{branch}.end"))
    }

    fn item(
        &mut self,
        item: &Item,
        from: &str,
        ty: &HirType,
    ) -> Result<(String, String), Diagnostic> {
        Ok(match item {
            Item::Array(child) => {
                let at = self.array(child, from)?;
                (format!("%a{}", child.sample.0), at)
            }
            Item::Record(record) => self.record(record, from)?,
            Item::Number(encoding) => (self.number(from, ty, *encoding)?, from.to_owned()),
            Item::Bool => {
                let bits = self.read(&format!("{from}.bool"), 1, "i8");
                let value = format!("%{from}.boolean");
                let _ = writeln!(self.out, "  {value} = trunc i8 {bits} to i1");
                (value, from.to_owned())
            }
        })
    }

    fn record(&mut self, record: &Record, from: &str) -> Result<(String, String), Diagnostic> {
        let name = format!("%o{}", record.sample.0);
        let allocate = super::allocation(
            self.program,
            &self.program.cycle_graph,
            self.func,
            record.sample,
            &name,
            self.platform,
        )?;
        let _ = writeln!(self.out, "  {allocate}");
        let mut at = from.to_owned();
        for field in &record.fields {
            let label = format!("o{}.f{}", record.sample.0, field.index);
            let _ = writeln!(self.out, "  br label %{label}\n{label}:");
            let (value, ended) = self.item(&field.item, &label, &field.ty)?;
            at = ended;
            let (offset, ty) = super::field_at(
                self.program,
                self.func,
                record.sample,
                field.index,
                &field.ty,
            )?;
            let _ = writeln!(
                self.out,
                "  %{label}.slot = getelementptr i8, ptr {name}, i64 {offset}\n  \
                 store {ty} {value}, ptr %{label}.slot",
            );
        }
        Ok((name, at))
    }

    fn length(&mut self, fixed: Option<u32>, branch: &str) -> String {
        if let Some(length) = fixed {
            return format!("{length}.0");
        }
        let bits = self.read(&format!("{branch}.length"), 4, "i32");
        let _ = writeln!(
            self.out,
            "  %{branch}.count = zext i32 {bits} to i64\n  \
             %{branch}.count.f64 = uitofp i32 {bits} to double"
        );
        format!("%{branch}.count.f64")
    }

    fn read(&mut self, id: &str, bytes: u8, ty: &str) -> String {
        let _ = writeln!(
            self.out,
            "  %{id}.read = load ptr, ptr %cursor\n  \
             %{id}.value = load {ty}, ptr %{id}.read, align 1\n  \
             %{id}.advance = getelementptr inbounds i8, ptr %{id}.read, i64 {bytes}\n  \
             store ptr %{id}.advance, ptr %cursor"
        );
        format!("%{id}.value")
    }

    fn number(
        &mut self,
        id: &str,
        destination: &HirType,
        encoding: NumberData,
    ) -> Result<String, Diagnostic> {
        let ty = ty_of(destination, self.func)?;
        let id = format!("{id}.number");
        let (raw, value, conversion) = match encoding {
            NumberData::Float => {
                let value = self.read(&id, 8, "double");
                if ty == "double" {
                    return Ok(value);
                }
                ("double".to_owned(), value, "fptrunc")
            }
            NumberData::Integer { bytes, signed } => {
                let bits = bytes * 8;
                let raw = format!("i{bits}");
                let value = self.read(&id, bytes, &raw);
                if raw == ty {
                    return Ok(value);
                }
                (raw, value, integer_conversion(destination, bits, signed))
            }
        };
        let answer = format!("%{id}.cast");
        let _ = writeln!(self.out, "  {answer} = {conversion} {raw} {value} to {ty}");
        Ok(answer)
    }
}

fn integer_conversion(destination: &HirType, bits: u8, signed: bool) -> &'static str {
    match destination {
        HirType::Int { bits: target, .. } if *target < bits => "trunc",
        HirType::Int { .. } if signed => "sext",
        HirType::Int { .. } => "zext",
        HirType::Float { .. } if signed => "sitofp",
        _ => "uitofp",
    }
}
