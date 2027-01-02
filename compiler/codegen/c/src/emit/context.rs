use super::support::UnicodeNeeds;
use super::{EntryAbi, dispatch_abi};
use nts_codegen_common::emission_reach::Reached;
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::product::Product;
use nts_codegen_common::release::TypedReleases;
use nts_core::hir::memory::SiteSlots;
use nts_core::hir::native::NativeAbi;
use nts_core::hir::string_units::FuncViews;
use nts_core::hir::{Callee, Func, HirType, Program, ValueId};
use nts_diagnostics::Diagnostic;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;

#[derive(Clone, Copy)]
pub(super) enum HelperName {
    Object,
    Receiver,
    Visitor,
    Slot,
    Bytes,
    Minimum,
    Argument,
    Out,
}

/// File-scope names, allocated once in stable HIR order. Public entry points
/// keep their published ABI; private names retain source text for perf/gdb.
///
/// The private image is injective: its final decimal ordinal identifies the
/// source owner, even if two readable source spellings coincide. Function and
/// global prefixes are distinct from each other and every other generated
/// family. Their implementation-reserved prefix is disjoint from C keywords
/// and conforming included-header/libc names, including macros. Source text
/// cannot impersonate that identity by spelling a reserved prefix itself.
///
/// Published ABI spellings are deliberately outside that private image. They
/// remain the author's boundary contract; a conflicting native declaration is
/// refused rather than silently merged with the published definition. Every
/// public `__nts_` spelling is refused independently of today's generated names.
/// Reserved-looking private source names use `c_private_source`'s reversible
/// escape; HIR/diagnostics retain their original source names.
pub(super) struct Emission<'a> {
    pub(super) source: &'a Program,
    pub(super) identities: nts_core::hir::ClassLayouts<'a>,
    pub(super) dispatch_abi: dispatch_abi::Plan<'a>,
    pub(super) source_symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    helper_names: [String; 8],
    native_symbols: std::rc::Rc<nts_codegen_common::native_symbols::NativeSymbols<'a>>,
    pub(super) regexps: nts_codegen_common::regexp::MatcherIndex<'a>,
    pub(super) census: Option<&'a nts_core::hir::memory::EmissionSites>,
    /// The body view after the backend's refusals, during assembly.
    pub(super) reached: Option<&'a Reached<'a>>,
    /// What the program is built into: a library's exports are host entries.
    pub(super) product: Product,
}

impl<'a> Emission<'a> {
    #[cfg(test)]
    pub(super) fn new(source: &'a Program) -> Self {
        Self::planned(&EntryAbi::new(source))
    }

    pub(super) fn planned(plan: &EntryAbi<'a>) -> Self {
        let helper_names = [
            "object", "self", "visit", "slot", "bytes", "minimum", "a", "out",
        ]
        .map(|label| format!("__nts_{label}"));
        Self {
            source: plan.program(),
            identities: nts_core::hir::ClassLayouts::new(plan.program()),
            dispatch_abi: plan.clone(),
            source_symbols: std::rc::Rc::clone(&plan.source_symbols),
            helper_names,
            native_symbols: std::rc::Rc::clone(&plan.native_symbols),
            regexps: nts_codegen_common::regexp::MatcherIndex::placed(plan.program()),
            census: None,
            reached: None,
            product: Product::Program,
        }
    }

    pub(super) fn native_name<'b>(
        &'b self,
        target: &'b nts_core::hir::native::Function,
    ) -> &'b str {
        self.native_symbols.function(target)
    }

    pub(super) fn class_gtype(&self, class: &str) -> Option<&str> {
        self.native_symbols.class_gtype(class)
    }

    pub(super) fn gtype_name<'b>(
        &'b self,
        gtype: &'b nts_core::hir::native::GType,
    ) -> Option<&'b str> {
        self.native_symbols.gtype(gtype)
    }

    /// One ordered table per helper scope. A declaration and its uses capture
    /// the same entry; neither reconstructs a parameter's C spelling.
    pub(super) fn helper_scope<const N: usize>(&self, labels: [HelperName; N]) -> [&str; N] {
        labels.map(|label| self.helper_names[label as usize].as_str())
    }

    pub(super) fn argument_names(&self, length: usize) -> Vec<String> {
        let [prefix] = self.helper_scope([HelperName::Argument]);
        (0..length).map(|at| format!("{prefix}{at}")).collect()
    }

    pub(super) fn reserved_public_names(&self) -> Vec<Diagnostic> {
        self.source_symbols.reserved_public_names()
    }

    pub(super) fn declaration(&self, callee: &Callee) -> Option<&Func> {
        self.source_symbols.declaration(callee)
    }

    pub(super) fn function(&self, name: &str) -> String {
        self.source_symbols.function(name)
    }

    pub(super) fn native_funcs(&self) -> impl Iterator<Item = &Func> {
        self.reached.into_iter().flat_map(Reached::bodies).chain(
            self.reached
                .is_none()
                .then_some(self.source)
                .into_iter()
                .flat_map(Program::native_funcs),
        )
    }

    /// HIR body edits preserve the entry shape. Queries owned by the entry
    /// plan must still use the original declaration's identity.
    pub(super) fn entry_declaration<'f>(&'f self, func: &'f Func) -> &'f Func {
        self.dispatch_abi.function_named(&func.name).unwrap_or(func)
    }

    pub(super) fn direct_arguments(
        &self,
        function: &Func,
        arguments: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        if let (Some(ty), Some(argument)) = (self.receiver_type(function), arguments.first_mut()) {
            *argument = format!("({ty})({argument})");
        }
        self.pad_arguments(function, arguments)?;
        self.dispatch_abi
            .definition_convention(function)
            .arguments(self.dispatch_abi.parameter_types(function), arguments);
        Ok(())
    }

    pub(super) fn dispatch_arguments(
        &self,
        function: &Func,
        arguments: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        self.pad_arguments(function, arguments)?;
        dispatch_abi::Convention::Internal
            .arguments(self.dispatch_abi.parameter_types(function), arguments);
        Ok(())
    }

    fn pad_arguments(
        &self,
        function: &Func,
        arguments: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        let supplied = arguments.len().saturating_sub(function.params.len());
        for ty in self
            .dispatch_abi
            .parameters
            .extra(function)
            .iter()
            .skip(supplied)
        {
            let ty = dispatch_abi::channel_type(self, ty, false, &function.origin)?;
            arguments.push(format!("({ty}){{0}}"));
        }
        Ok(())
    }

    pub(super) fn receiver_type(&self, function: &Func) -> Option<&'static str> {
        self.dispatch_abi.receiver_type(function)
    }
}

impl std::ops::Deref for Emission<'_> {
    type Target = Program;
    fn deref(&self) -> &Program {
        self.source
    }
}

/// Facts the edited body still has a definition for. Store pruning preserves
/// the representation of retained values and the IDs assigned to their sites.
#[derive(Default)]
pub(super) struct RetainedFacts {
    inline_strings: FxHashSet<ValueId>,
    census_sites: FxHashMap<ValueId, SiteSlots>,
}

impl RetainedFacts {
    pub(super) fn from_body(program: &Emission<'_>, func: &Func) -> Self {
        let mut facts = Self::default();
        for block in &func.blocks {
            for &value in block.params.iter().chain(&block.ops) {
                if program.inline_strings.contains(func, value) {
                    facts.inline_strings.insert(value);
                }
                if let Some(census) = program.census {
                    let slots = census.operation(func, value);
                    if slots.packed() != 0 {
                        facts.census_sites.insert(value, slots);
                    }
                }
            }
        }
        facts
    }
}

/// What an emitter needs beyond the function it is emitting.
///
/// Layouts come from the program because a field's name and position are a
/// property of its *type*, not of the function reading it; literals come from
/// the program because two functions naming the same string must reach the same
/// static.
pub(super) struct Context<'a> {
    pub(super) program: &'a Emission<'a>,
    /// Object aliases have one physical C struct, independent of contracts.
    pub(super) layouts: &'a nts_core::hir::fields::LayoutIndex,
    /// Which arrays of references can be in a cycle, decided once for the
    /// program: the descriptor an allocation names is the answer the collector
    /// acts on, so every allocation has to ask the same one.
    pub(super) cycles: &'a nts_core::hir::Cycles,
    /// Which layouts' objects die through a release specialized by type.
    pub(super) typed: &'a TypedReleases,
    /// The target's C ABI, which decides every size and offset emitted.
    pub(super) abi: NativeAbi,
    pub(super) literals: &'a Literals,
    pub(super) literal_data: &'a nts_core::hir::literal_data::Plans,
    pub(super) templates: bool,
    /// Whether the product's exports enter through its start
    /// ([`nts_codegen_common::product::Product::enters`]).
    pub(super) enters: bool,
    /// Values something in this function reads.
    ///
    /// A call whose result nobody wants still has to happen, so dead-code
    /// elimination keeps it — but assigning it to a local nobody reads is
    /// `-Wunused-but-set-variable`, which is an error under the flags the
    /// generated file is compiled with. `c.advance();` as a statement is
    /// exactly that.
    pub(super) read: FxHashSet<ValueId>,
    pub(super) string_views: Option<&'a FuncViews>,
    /// The element storage views of this body (`hir::array_storage`): the
    /// program's plan, or the plan of the body as the emitter edited it.
    pub(super) array_views: Option<&'a nts_core::hir::array_storage::FuncViews>,
    pub(super) retained: Option<&'a RetainedFacts>,
    pub(super) uses: RefCell<BodyUses>,
}

impl Context<'_> {
    pub(super) fn inline_string(&self, func: &Func, value: ValueId) -> bool {
        self.retained.map_or_else(
            || self.program.inline_strings.contains(func, value),
            |facts| facts.inline_strings.contains(&value),
        )
    }

    pub(super) fn inline_comparison_mask(&self, func: &Func, lhs: ValueId, rhs: ValueId) -> u32 {
        self.retained.map_or_else(
            || self.program.inline_strings.comparison_mask(func, lhs, rhs),
            |facts| {
                u32::from(facts.inline_strings.contains(&lhs))
                    | (u32::from(facts.inline_strings.contains(&rhs)) << 1)
            },
        )
    }

    pub(super) fn census_site(&self, func: &Func, value: ValueId) -> SiteSlots {
        if let Some(facts) = self.retained {
            return facts.census_sites.get(&value).copied().unwrap_or_default();
        }
        self.program
            .census
            .map_or_else(SiteSlots::default, |census| census.operation(func, value))
    }

    /// Record only an external helper after its call is known writable.
    pub(super) fn record_unicode_call(&self, callee: &Callee) {
        if let Callee::External(name) = callee {
            self.uses.borrow_mut().unicode.record(name);
        }
    }

    /// Exact C object-type equality, without granting an assignability edge.
    pub(super) fn same_object_type(&self, left: &HirType, right: &HirType) -> bool {
        self.layouts
            .of(left)
            .is_some_and(|layout| self.layouts.of(right) == Some(layout))
    }
}

/// References recorded as each body is written, discarded with refused bodies.
#[derive(Default)]
pub(super) struct BodyUses {
    pub(super) unicode: UnicodeNeeds,
    pub(super) dispatch: FxHashSet<usize>,
}
