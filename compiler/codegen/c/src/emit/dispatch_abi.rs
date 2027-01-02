//! The C calling convention for program-owned definitions and dispatch entries.
//!
//! Equal pointer bits do not make different C function types compatible.
//! Receiver-only differences are removed at the definition, with a typed
//! projection inside the body. An adapter exists only when another argument
//! or result really changes representation at the dispatch boundary.

use super::{Emission, c_type_of, format_signature, return_c_type};
use nts_codegen_common::CodeWriter;
use nts_core::hir::{Func, HirType, Layout, ManagedType, OpKind, Program};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;
type LayoutRows<'a> =
    FxHashMap<*const nts_core::hir::Layout, (usize, Result<Vec<Option<&'a str>>, String>)>;
mod callbacks;
mod printers;
mod publication;
pub(super) use nts_codegen_common::callback_abi::slot_argument;
pub(super) use publication::{DispatchUses, Published, ValueReader};
pub use publication::{PhysicalEntry, PhysicalValue, PublishedEntries};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receiver {
    Header,
    Task,
}

#[derive(Debug)]
struct Entry {
    ordinal: usize,
    receiver: Receiver,
    adapter: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum Convention {
    Internal,
    Boundary,
}

impl Convention {
    pub(super) fn splits(self, ty: &HirType) -> bool {
        matches!((self, ty), (Self::Internal, HirType::Erased))
    }

    pub(super) fn parameter(
        self,
        ty: &HirType,
        name: Option<&str>,
        scalar_type: impl FnOnce() -> Result<String, Diagnostic>,
        out: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        if self.splits(ty) {
            out.extend(match name {
                Some(name) => [
                    format!("uint32_t {name}_tag"),
                    format!("uint64_t {name}_payload"),
                ],
                None => ["uint32_t".to_owned(), "uint64_t".to_owned()],
            });
        } else {
            let scalar = scalar_type()?;
            out.push(match name {
                Some(name) => format!("{scalar} {name}"),
                None => scalar,
            });
        }
        Ok(())
    }

    pub(super) fn arguments<'a>(
        self,
        types: impl Iterator<Item = &'a HirType>,
        arguments: &mut Vec<String>,
    ) {
        if !matches!(self, Self::Internal) {
            return;
        }
        let mut split = types
            .enumerate()
            .filter(|(_, ty)| self.splits(ty))
            .peekable();
        if split.peek().is_none() {
            return;
        }
        for (at, argument) in std::mem::take(arguments).into_iter().enumerate() {
            if split.next_if(|(index, _)| *index == at).is_some() {
                arguments.extend([format!("({argument}).tag"), format!("({argument}).payload")]);
            } else {
                arguments.push(argument);
            }
        }
    }
}

pub(super) fn erased_value(name: &str) -> String {
    format!("(NtsValue){{.tag = {name}_tag, .payload = {name}_payload}}")
}

/// Bound to one immutable Program. Names here are the Program's unique Func
/// identities, indexed once; source spelling never selects an ABI role.
#[derive(Debug, Clone)]
pub struct Plan<'a> {
    program: &'a Program,
    functions: Rc<FxHashMap<&'a str, &'a Func>>,
    entries: Rc<FxHashMap<&'a str, Entry>>,
    printers: Rc<FxHashSet<&'a str>>,
    tasks: Rc<FxHashSet<&'a str>>,
    rows: Rc<LayoutRows<'a>>,
    globals: Rc<FxHashMap<*const nts_core::hir::Global, usize>>,
    pub(super) value_readers: bool,
    pub(super) parameters: Rc<nts_codegen_common::entry_parameters::EntryParameters<'a>>,
    pub(super) callbacks: Rc<nts_codegen_common::callback_abi::Callbacks<'a>>,
    pub(super) source_symbols: Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    pub(super) native_symbols: Rc<nts_codegen_common::native_symbols::NativeSymbols<'a>>,
    seal: Rc<()>,
}

impl<'a> Plan<'a> {
    /// The physical row that C writes, including the callback column
    /// overrides. Reachability and emission consult the same projection.
    pub(super) fn physical_row(
        &self,
        layout: &Layout,
    ) -> Result<Vec<Option<RowTarget<'a>>>, String> {
        let mut row = self
            .row(layout)?
            .iter()
            .map(|name| name.map(RowTarget::Entry))
            .collect();
        self.callbacks.fill_row(layout, &mut row, |func, adapter| {
            Some(RowTarget::Callback(&func.name, adapter))
        });
        Ok(row)
    }

    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        Self::with_source_symbols(
            program,
            Rc::new(nts_codegen_common::source_symbols::SourceSymbols::new(
                program,
            )),
        )
    }

    /// Share the frozen source ABI with another native backend.
    #[must_use]
    pub fn with_source_symbols(
        program: &'a Program,
        symbols: Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    ) -> Self {
        Self::build(program, false, symbols)
    }

    /// Request readers consumed by a separately emitted addon. Ordinary
    /// native products do not pay for readers they never use.
    #[must_use]
    pub fn for_addon(program: &'a Program) -> Self {
        Self::build(
            program,
            true,
            Rc::new(nts_codegen_common::source_symbols::SourceSymbols::new(
                program,
            )),
        )
    }

    fn build(
        program: &'a Program,
        value_readers: bool,
        source_symbols: Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    ) -> Self {
        let functions: FxHashMap<_, _> = program
            .funcs
            .iter()
            .map(|function| (function.name.as_str(), function))
            .collect();
        let mut table: FxHashSet<_> = program.dispatch_targets().collect();
        let printers: FxHashSet<_> = program.printing_functions().collect();
        table.extend(printers.iter().copied());
        let mut tasks = FxHashSet::default();
        for function in &program.funcs {
            for block in &function.blocks {
                for value in &block.ops {
                    if let OpKind::Suspend { resume, .. } = &function.value(*value).kind {
                        tasks.insert(resume.as_str());
                    }
                }
            }
        }
        let parameters = Rc::new(nts_codegen_common::entry_parameters::EntryParameters::new(
            program,
        ));
        let mut entries = FxHashMap::default();
        // Stable Func order also fixes private adapter names independently of
        // hash iteration and of how many times a descriptor names the entry.
        for (ordinal, function) in program.funcs.iter().enumerate() {
            let name = function.name.as_str();
            let receiver = if parameters.task_receiver(function) {
                Receiver::Task
            } else if table.contains(name) {
                Receiver::Header
            } else {
                continue;
            };
            let changes_channel = function
                .params
                .iter()
                .skip(1)
                .any(|param| object_reference(&param.ty))
                || object_reference(&function.return_type)
                || (source_symbols.is_public(name)
                    && function
                        .params
                        .iter()
                        .map(|param| &param.ty)
                        .chain(parameters.extra(function).iter().copied())
                        .any(|ty| Convention::Internal.splits(ty)));
            entries.insert(
                name,
                Entry {
                    ordinal,
                    receiver,
                    adapter: changes_channel.then(|| format!("__nts_dispatch_{ordinal}")),
                },
            );
        }
        let callbacks = nts_codegen_common::callback_abi::Callbacks::new(program);
        Self {
            program,
            functions: Rc::new(functions),
            entries: Rc::new(entries),
            printers: Rc::new(printers),
            tasks: Rc::new(tasks),
            rows: Rc::new(
                program
                    .layouts
                    .iter()
                    .enumerate()
                    .map(|(at, layout)| {
                        (
                            std::ptr::from_ref(layout),
                            (at, program.native_methods(layout)),
                        )
                    })
                    .collect(),
            ),
            callbacks: Rc::new(callbacks),
            globals: Rc::new(if value_readers {
                program
                    .globals
                    .iter()
                    .enumerate()
                    .map(|(at, global)| (std::ptr::from_ref(global), at))
                    .collect()
            } else {
                FxHashMap::default()
            }),
            value_readers,
            parameters,
            source_symbols,
            native_symbols: Rc::new(nts_codegen_common::native_symbols::NativeSymbols::new(
                program,
            )),
            seal: Rc::new(()),
        }
    }

    pub(super) fn function_named(&self, name: &str) -> Option<&'a Func> {
        self.functions.get(name).copied()
    }

    /// The canonical receiver is the real definition's first parameter. The
    /// original SSA parameter is a local projection, never a second call.
    #[must_use]
    pub fn receiver_type(&self, function: &Func) -> Option<&'static str> {
        self.owns(function).then_some(())?;
        self.entries
            .get(function.name.as_str())
            .map(|entry| match entry.receiver {
                Receiver::Header => "NtsHeader *",
                Receiver::Task => "void *",
            })
    }

    pub(super) fn dispatch_receiver(&self, function: &Func) -> &'static str {
        if self.parameters.task_receiver(function) {
            "void *"
        } else {
            "NtsHeader *"
        }
    }

    pub(super) fn parameter_types<'b>(
        &'b self,
        function: &'b Func,
    ) -> impl Iterator<Item = &'b HirType> {
        function
            .params
            .iter()
            .map(|param| &param.ty)
            .chain(self.parameters.extra(function).iter().copied())
    }

    /// Public functions retain the aggregate for their external callers.
    /// An indirect entry for such a function adapts the internal convention.
    pub(super) fn definition_convention(&self, function: &Func) -> Convention {
        if self.owns(function) && !self.source_symbols.is_public(&function.name) {
            Convention::Internal
        } else {
            Convention::Boundary
        }
    }

    pub(super) fn definition_parameter(
        &self,
        program: &Emission<'_>,
        function: &Func,
        at: usize,
        name: Option<&str>,
        out: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        if let Some(param) = function.params.get(at) {
            self.definition_convention(function).parameter(
                &param.ty,
                name,
                || {
                    if at == 0
                        && let Some(receiver) = self.receiver_type(function)
                    {
                        Ok(receiver.to_owned())
                    } else {
                        c_type_of(program, &param.ty, &param.origin)
                    }
                },
                out,
            )
        } else {
            let ty = self.parameters.extra(function)[at - function.params.len()];
            self.definition_convention(function).parameter(
                ty,
                name,
                || channel_type(program, ty, false, &function.origin),
                out,
            )
        }
    }

    pub(super) fn dispatch_parameters(
        &self,
        program: &Emission<'_>,
        function: &Func,
        named: bool,
    ) -> Result<Vec<String>, Diagnostic> {
        dispatch_parameters(
            program,
            self.parameter_types(function),
            self.dispatch_receiver(function),
            &function.origin,
            named,
        )
    }

    fn symbol(&self, program: &Emission<'_>, name: &str) -> String {
        self.entries
            .get(name)
            .and_then(|entry| entry.adapter.clone())
            .unwrap_or_else(|| program.function(name))
    }

    /// Spell a reference from a native table or an interface fallback call.
    /// The caller retains the recording only if it keeps that output.
    pub(super) fn reference(
        &self,
        program: &Emission<'_>,
        name: &str,
        entries: &mut FxHashSet<usize>,
    ) -> String {
        if let Some(entry) = self.entries.get(name) {
            entries.insert(entry.ordinal);
        }
        self.symbol(program, name)
    }

    pub(super) fn printer_symbol(&self, program: &Emission<'_>, name: &str) -> String {
        self.function_named(name)
            .and_then(|f| self.parameters.printer_adapter(f))
            .map_or_else(|| program.function(name), str::to_owned)
    }

    /// Adapters precede tables and follow all body prototypes. A refused body
    /// never licenses an adapter or a table entry.
    pub(super) fn emit_adapters(
        &self,
        writer: &mut CodeWriter,
        program: &Emission<'_>,
        defined: &FxHashSet<String>,
        dispatch: &DispatchUses,
    ) -> Result<(), Diagnostic> {
        printers::emit(self, writer, program, defined)?;
        for (ordinal, function) in program.funcs.iter().enumerate() {
            if !defined.contains(&program.function(&function.name)) {
                continue;
            }
            if dispatch.entries.contains(&ordinal) {
                if let Some(name) = self
                    .entries
                    .get(function.name.as_str())
                    .and_then(|entry| entry.adapter.as_deref())
                {
                    emit_reference_adapter(writer, program, function, name)?;
                }
                let pointer = pointer_type(
                    program,
                    &function.return_type,
                    self.parameter_types(function),
                    self.dispatch_receiver(function),
                    &function.origin,
                )?;
                let symbol = self.symbol(program, &function.name);
                writer.line(&function.origin, format!(
                    "_Static_assert(_Generic(&{symbol}, {pointer}: 1, default: 0), \"dispatch entry ABI\");"));
            }
            if self.printers.contains(function.name.as_str()) {
                let symbol = self.printer_symbol(program, &function.name);
                writer.line(&function.origin, format!(
                    "_Static_assert(_Generic(&{symbol}, NtsPrinterEntry: 1, default: 0), \"printer entry ABI\");"));
            }
            if self.tasks.contains(function.name.as_str()) {
                let symbol = program.function(&function.name);
                writer.line(&function.origin, format!(
                    "_Static_assert(_Generic(&{symbol}, NtsTaskEntry: 1, default: 0), \"task entry ABI\");"));
            }
        }
        callbacks::emit(&self.callbacks, writer, program, &dispatch.callbacks)
    }
}

fn object_reference(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Object(_)))
}

pub(super) fn channel_type(
    program: &Emission<'_>,
    ty: &HirType,
    receiver: bool,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    if receiver || object_reference(ty) {
        Ok("NtsHeader *".to_owned())
    } else {
        return_c_type(program, ty, origin)
    }
}

pub(super) fn pointer_type<'a>(
    program: &Emission<'_>,
    returns: &HirType,
    parameters: impl Iterator<Item = &'a HirType>,
    receiver: &str,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let params = dispatch_parameters(program, parameters, receiver, origin, false)?;
    Ok(format!(
        "{} (*)({})",
        channel_type(program, returns, false, origin)?,
        if params.is_empty() {
            "void".to_owned()
        } else {
            params.join(", ")
        }
    ))
}

fn dispatch_parameters<'a>(
    program: &Emission<'_>,
    parameters: impl Iterator<Item = &'a HirType>,
    receiver: &str,
    origin: &Origin,
    named: bool,
) -> Result<Vec<String>, Diagnostic> {
    let mut out = Vec::new();
    for (at, ty) in parameters.enumerate() {
        let name = named.then(|| format!("__nts_a{at}"));
        Convention::Internal.parameter(
            ty,
            name.as_deref(),
            || {
                if at == 0 {
                    Ok(receiver.to_owned())
                } else {
                    channel_type(program, ty, false, origin)
                }
            },
            &mut out,
        )?;
    }
    Ok(out)
}

fn emit_reference_adapter(
    writer: &mut CodeWriter,
    program: &Emission<'_>,
    function: &Func,
    name: &str,
) -> Result<(), Diagnostic> {
    let parameters = program
        .dispatch_abi
        .dispatch_parameters(program, function, true)?;
    let returns = channel_type(program, &function.return_type, false, &function.origin)?;
    writer.line(
        &function.origin,
        format!(
            "{} {{",
            format_signature(name, &returns, &parameters, false)
        ),
    );
    let arguments = adapter_arguments(program, function)?;
    let call = format!(
        "{}({})",
        program.function(&function.name),
        arguments.join(", ")
    );
    writer.indent();
    let statement = if function.return_type == HirType::Void {
        format!("{call};")
    } else if object_reference(&function.return_type) {
        format!("return (NtsHeader *){call};")
    } else {
        format!("return {call};")
    };
    writer.line(&function.origin, statement);
    writer.dedent();
    writer.line(&function.origin, "}");
    Ok(())
}

fn adapter_arguments(program: &Emission<'_>, function: &Func) -> Result<Vec<String>, Diagnostic> {
    let plan = &program.dispatch_abi;
    let convention = plan.definition_convention(function);
    let mut arguments = Vec::new();
    for (at, ty) in plan.parameter_types(function).enumerate() {
        let name = format!("__nts_a{at}");
        if convention.splits(ty) {
            arguments.extend([format!("{name}_tag"), format!("{name}_payload")]);
        } else if Convention::Internal.splits(ty) {
            arguments.push(erased_value(&name));
        } else if at == 0
            && let Some(receiver) = plan.receiver_type(function)
        {
            arguments.push(format!("({receiver})({name})"));
        } else if at != 0
            && object_reference(ty)
            && let Some(param) = function.params.get(at)
        {
            let wanted = c_type_of(program, ty, &param.origin)?;
            arguments.push(format!("({wanted}){name}"));
        } else {
            arguments.push(name);
        }
    }
    Ok(arguments)
}
/// The function referenced by a native row cell and the receiver ABI it uses.
#[derive(Clone, Copy)]
pub(super) enum RowTarget<'p> {
    Entry(&'p str),
    Callback(&'p str, Option<usize>),
}

impl<'p> RowTarget<'p> {
    pub(super) fn function(self) -> &'p str {
        match self {
            Self::Entry(name) | Self::Callback(name, _) => name,
        }
    }
}
