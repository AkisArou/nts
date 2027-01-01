use super::{
    Absent, Diagnostic, Frame, FuncBuilder, HirType, TEXT, TypeId, TypeKind, ValueId, syntax,
};
use nts_semantic_schema::walk;

impl FuncBuilder<'_> {
    pub(super) fn inspects_callable(&self, owner: TypeId) -> bool {
        crate::hir::is_class_token(owner)
            || crate::hir::is_closure_type(owner)
            || self
                .snapshot
                .types
                .get(owner.0 as usize)
                .is_some_and(|record| matches!(record.kind, TypeKind::Function(_)))
    }

    pub(super) fn inspect_callable(
        &mut self,
        site: super::NodeId,
        value: ValueId,
        owner: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let actual = self.known_allocation(value).unwrap_or(owner);
        let name = self
            .function_name(site, value, actual, "name")?
            .ok_or_else(|| self.unsupported(site, "a callable without a name description"))?;
        if crate::hir::is_class_token(actual) {
            return self.inspect_call(site, "inspectConstructor", vec![name]);
        }
        let kind = if crate::hir::is_closure_type(actual)
            && let Some(closure) = self.closures.get(super::super::closure_index(actual))
        {
            let asynchronous =
                walk::child(self.snapshot, closure.node, "modifiers").is_some_and(|modifiers| {
                    self.children(modifiers)
                        .iter()
                        .any(|&modifier| self.kind_of(modifier) == Some(syntax::ASYNC_KEYWORD))
                });
            let generator = walk::child(self.snapshot, closure.node, "asteriskToken").is_some();
            match (asynchronous, generator) {
                (true, true) => "AsyncGeneratorFunction",
                (true, false) => "AsyncFunction",
                (false, true) => "GeneratorFunction",
                (false, false) => "Function",
            }
        } else {
            "Function"
        };
        let kind = self.inspect_text(kind, site);
        self.inspect_call(site, "inspectCallable", vec![kind, name])
    }

    pub(super) fn inspect_date(
        &mut self,
        site: super::NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let time = self.call_runtime(
            "nts_date_value",
            vec![value],
            HirType::NUMBER,
            &self.origin(site),
        );
        self.inspect_call(site, "inspectDate", vec![time])
    }

    pub(super) fn inspect_regexp(
        &mut self,
        frame: Frame,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        // The native matcher already carries its canonical slash-delimited text.
        let erased = self.erased(value, Absent::Impossible, &origin);
        let text = self.call_runtime("nts_value_to_string", vec![erased], TEXT, &origin);
        if !frame.hidden {
            return Ok(text);
        }
        let index = self.call_runtime(
            "nts_regexp_last_index",
            vec![value],
            HirType::NUMBER,
            &origin,
        );
        let index = self.inspected(site, index)?;
        self.inspect_call(
            site,
            "inspectRegExpWithIndex",
            vec![frame.state, frame.depth, text, index],
        )
    }
}
