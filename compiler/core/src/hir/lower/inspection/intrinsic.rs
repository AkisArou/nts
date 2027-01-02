use super::{
    Absent, Diagnostic, Frame, FuncBuilder, HirType, ManagedType, NodeId, OpKind, TEXT, TypeId,
    TypeKind, ValueId, syntax,
};
use crate::hir::ClassTest;
use nts_semantic_schema::walk;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallableKind {
    Function,
    Async,
    Generator,
    AsyncGenerator,
}

impl CallableKind {
    const NON_PLAIN: [Self; 3] = [Self::Async, Self::Generator, Self::AsyncGenerator];

    fn at(builder: &FuncBuilder<'_>, node: NodeId) -> Self {
        let asynchronous = walk::child(builder.snapshot, node, "modifiers").is_some_and(|list| {
            builder
                .children(list)
                .iter()
                .any(|&modifier| builder.kind_of(modifier) == Some(syntax::ASYNC_KEYWORD))
        });
        let generator = walk::child(builder.snapshot, node, "asteriskToken").is_some();
        match (asynchronous, generator) {
            (true, true) => Self::AsyncGenerator,
            (true, false) => Self::Async,
            (false, true) => Self::Generator,
            (false, false) => Self::Function,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Function => "Function",
            Self::Async => "AsyncFunction",
            Self::Generator => "GeneratorFunction",
            Self::AsyncGenerator => "AsyncGeneratorFunction",
        }
    }
}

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

    pub(super) fn console_callable_type(&self, mut value: ValueId) -> Option<TypeId> {
        loop {
            let op = &self.values[value.0 as usize];
            match op.kind {
                OpKind::Convert(inner)
                | OpKind::Erase {
                    value: inner,
                    absent: Absent::Impossible,
                    ..
                } => value = inner,
                _ => match op.ty {
                    HirType::Managed(ManagedType::Object(owner)) => return Some(owner),
                    _ => return None,
                },
            }
        }
    }

    pub(super) fn inspect_callable(
        &mut self,
        frame: Frame,
        value: ValueId,
        owner: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        if frame.hidden {
            return Err(self.unsupported(
                site,
                "console %o of a callable without its hidden properties",
            ));
        }
        let actual = self.console_callable_type(value).unwrap_or(owner);
        if crate::hir::is_class_token(actual) {
            return self.inspect_constructor(frame, value, actual);
        }
        if self
            .snapshot
            .types
            .get(owner.0 as usize)
            .is_some_and(|record| {
                matches!(record.kind, TypeKind::Function(signature)
                if self.snapshot.signatures[signature.0 as usize].is_construct)
            })
            && !crate::hir::is_closure_type(actual)
        {
            return Err(self.unsupported(
                site,
                "console inspection of a constructor without its class identity",
            ));
        }
        let name = self
            .function_name(site, value, actual, "name")?
            .ok_or_else(|| self.unsupported(site, "a callable without a name description"))?;
        let kind = self.inspect_callable_kind(site, value, actual);
        self.inspect_call(site, "inspectCallable", vec![kind, name])
    }

    fn inspect_callable_kind(&mut self, site: NodeId, value: ValueId, actual: TypeId) -> ValueId {
        if crate::hir::is_closure_type(actual)
            && let Some(closure) = self.closures.get(super::super::closure_index(actual))
        {
            return self.inspect_text(CallableKind::at(self, closure.node).label(), site);
        }
        // A signature does not distinguish an async or generator declaration
        // from an ordinary function with the same result. Test their actual
        // closure layouts, which are distinct even across identical signatures.
        let mut cases = CallableKind::NON_PLAIN.map(|kind| (kind, Vec::new()));
        for (index, closure) in self.closures.iter().enumerate() {
            if !closure.source.has_call_slot() || closure.refusal.is_some() {
                continue;
            }
            let kind = CallableKind::at(self, closure.node);
            if let Some((_, classes)) = cases.iter_mut().find(|(candidate, _)| *candidate == kind) {
                classes.push(super::super::closure_type(index));
            }
        }
        if cases.iter().all(|(_, classes)| classes.is_empty()) {
            return self.inspect_text(CallableKind::Function.label(), site);
        }
        let origin = self.origin(site);
        let erased = self.erased(value, Absent::Impossible, &origin);
        let join = self.new_block();
        for (kind, classes) in cases.into_iter().filter(|(_, classes)| !classes.is_empty()) {
            let matches = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes,
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (yes, next) = (self.new_block(), self.new_block());
            self.inspect_branch(matches, yes, next);
            self.switch_to(yes);
            let label = self.inspect_text(kind.label(), site);
            self.inspect_jump(join, vec![label]);
            self.switch_to(next);
        }
        let plain = self.inspect_text(CallableKind::Function.label(), site);
        self.inspect_jump(join, vec![plain]);
        let result = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        result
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
