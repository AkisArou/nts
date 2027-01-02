//! Discover and emit class method values and `Function.bind` wrappers.

use super::{
    Absent, BinOp, Callee, ClassTest, ClosureInfo, ClosureSource, Diagnostic, Facts, Field, Func,
    FuncBuilder, HirType, ManagedType, MemberKey, MethodAccessor, NodeId, OpKind, Param,
    ParamShape, RAISING_SUFFIX, SymbolFlags, SymbolId, Terminator, TypeId, TypeKind,
    UniformArguments, ValueId, closure_body_name, closure_index, closure_names, closure_type,
    literal_methods, member_dispatch_key, names_a_raising_copy, parameters_of, realm_functions,
    receiving_function_name, syntax, the_function_of,
};
use crate::hir::features::IntrinsicId;

/// One job per module an `import()` names: see [`ClosureSource::ModuleJob`].
/// Per module rather than per site, because what a job does depends only on the
/// module -- every `import()` of it settles with the same namespace or error.
/// One closure per `f.bind(...)` whose receiver is a function value: the bound
/// function it makes ([`ClosureSource::Bound`]). Refused in a generic context,
/// for the reason a reaction is: its fields are typed from the checker's types
/// at the site, which a copy re-types.
pub(super) fn bound_functions(probe: &FuncBuilder, closures: &mut Vec<ClosureInfo>) {
    for at in 0..probe.snapshot.nodes.len() {
        let site = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        let Some((receiver, method)) = probe
            .call_site(site)
            .and_then(|site| probe.member_access(site.callee))
        else {
            continue;
        };
        let function = probe
            .snapshot
            .node_types
            .get(&receiver)
            .and_then(|ty| probe.snapshot.types.get(ty.0 as usize))
            .is_some_and(|record| matches!(record.kind, TypeKind::Function(_)));
        if method != "bind" || !function {
            continue;
        }
        let generic = std::iter::successors(probe.node(site).parent, |at| probe.node(*at).parent)
            .any(|enclosing| {
                probe
                    .children(enclosing)
                    .into_iter()
                    .any(|child| probe.kind_of(child) == Some(syntax::TYPE_PARAMETER))
            });
        closures.push(ClosureInfo {
            source: ClosureSource::Bound,
            refusal: generic.then_some(A_BOUND_FUNCTION_IN_A_GENERIC),
            ..ClosureInfo::as_written(site)
        });
    }
}

/// Why a `bind` in a generic context is refused: see [`bound_functions`].
const A_BOUND_FUNCTION_IN_A_GENERIC: &str =
    "a `bind` inside a generic function or class, whose bound values a copy would re-type";

impl FuncBuilder<'_> {
    /// Binding a known function needs its reference and arguments evaluated.
    /// Only a consumer of the result needs the new function and its layout.
    pub(super) fn lower_discarded_bind(&mut self, id: NodeId) -> Result<bool, Diagnostic> {
        let Some(site) = self.call_site(id) else {
            return Ok(false);
        };
        let Some(member) = site.member(self) else {
            return Ok(false);
        };
        if self.kind_of(id) != Some(syntax::CALL_EXPRESSION)
            || site.optional
            || self.ends_an_optional_chain(member.access)
            || !self.is_function_typed(member.receiver)
            || self
                .member_access(member.access)
                .is_none_or(|(_, name)| name != "bind")
        {
            return Ok(false);
        }
        let builtin = self
            .snapshot
            .call_targets
            .get(&id)
            .and_then(|target| target.declaration)
            .and_then(|declaration| {
                self.snapshot
                    .declaration_sources
                    .get(declaration.source.0 as usize)
            })
            .is_some_and(|source| {
                nts_semantic_schema::Library::of_path(source.path.as_str())
                    == Some(nts_semantic_schema::Library::Es)
            });
        let arguments = site.arguments(self);
        if !builtin
            || arguments
                .iter()
                .any(|&argument| self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT))
        {
            return Ok(false);
        }
        let receiver = self.through_assertions(member.receiver);
        if let Some(result) = self.lower_named_reference_effects(receiver) {
            result?;
        } else if !self.lower_function_reference_effects(receiver)? {
            return Ok(false);
        }
        self.evaluate_selected_member_key(member.access)?;
        for argument in arguments {
            if let Some(result) = self.lower_named_reference_effects(argument) {
                result?;
            } else {
                self.lower_for_its_effects(argument)?;
            }
        }
        Ok(true)
    }

    /// These functions are guaranteed present after their reference evaluates.
    /// A possibly absent or computed function value still needs a value read.
    pub(super) fn lower_function_reference_effects(
        &mut self,
        id: NodeId,
    ) -> Result<bool, Diagnostic> {
        if matches!(
            self.kind_of(id),
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
        ) {
            return Ok(true);
        }
        if self.node(id).flags & syntax::NODE_FLAGS_OPTIONAL_CHAIN != 0 {
            return Ok(false);
        }
        if let Some(member) = self.member_reference(id)
            && let Some(symbol) = self.access_member_symbol(id, member.key)
            && self.snapshot.symbols[symbol.0 as usize]
                .declarations
                .iter()
                .any(|&declaration| {
                    self.kind_of(declaration) == Some(syntax::METHOD_DECLARATION)
                        && super::is_static_member(self.snapshot, declaration)
                })
            && let Some(reference) = self.ambient_static_reference(id, symbol)
        {
            self.check_ambient_value_root(id)?;
            self.read_constructor_binding(member.receiver, &reference)?;
            self.evaluate_selected_member_key(id)?;
            return Ok(true);
        }
        self.lower_literal_method_reference(id)
    }

    /// What a bound function holds and takes, from the `bind` call's node: its
    /// fields -- the function, the `this`, the bound arguments at the types the
    /// function declares for them -- and its own parameters and result, from the
    /// signature the checker gives the call. One derivation for the site that
    /// fills the fields and the body that reads them.
    fn bound_shape(
        &mut self,
        site: NodeId,
    ) -> Result<(Vec<Field>, Vec<Param>, HirType), Diagnostic> {
        if let Some(intrinsic) = self.bound_intrinsic(site) {
            return self.bound_intrinsic_shape(site, intrinsic);
        }
        let callee = self
            .call_site(site)
            .ok_or_else(|| self.unsupported(site, "a `bind` with no callee"))?
            .callee;
        let (function, _) = self
            .member_access(callee)
            .ok_or_else(|| self.unsupported(site, "a `bind` not on a member"))?;
        let signature_of = |this: &Self, node: NodeId| {
            this.snapshot
                .node_types
                .get(&node)
                .and_then(|ty| this.snapshot.types.get(ty.0 as usize))
                .and_then(|record| match record.kind {
                    TypeKind::Function(signature) => {
                        this.snapshot.signatures.get(signature.0 as usize)
                    }
                    _ => None,
                })
                .cloned()
        };
        let (Some(target), Some(result)) = (signature_of(self, function), signature_of(self, site))
        else {
            return Err(
                self.unsupported(site, "a `bind` whose function or result has no signature")
            );
        };
        let bound = self.arguments_of(site).len().saturating_sub(1);
        let function_ty = self
            .type_of(function)
            .ok_or_else(|| self.unrepresentable(function, "a bound function"))?;
        let mut fields = bound_target_fields(function_ty);
        for (at, parameter) in target.parameters.iter().take(bound).enumerate() {
            if parameter.rest {
                return Err(self.unsupported(site, "a `bind` that binds into a rest parameter"));
            }
            let ty = self
                .represent(parameter.ty)
                .ok_or_else(|| self.unrepresentable(site, "a bound argument"))?;
            fields.push(bound_argument_field(at, ty));
        }
        let params = self.bound_parameters(site, &result)?;
        let returns = self
            .represent(result.return_type)
            .ok_or_else(|| self.unrepresentable(site, "a bound function's result"))?;
        Ok((fields, params, returns))
    }

    pub(super) fn bound_intrinsic(&self, site: NodeId) -> Option<IntrinsicId> {
        let callee = self.call_site(site)?.callee;
        let (receiver, name) = self.member_access(callee)?;
        if name != "bind" {
            return None;
        }
        self.intrinsic_callback(receiver)
            .filter(|&intrinsic| realm_functions::supported_string_entry(intrinsic))
    }

    /// The stored target of a `bind` whose closure can be constructed.
    pub(super) fn bound_target_storage(&mut self, site: NodeId) -> Option<HirType> {
        let (fields, _, _) = self.bound_shape(site).ok()?;
        Some(fields.into_iter().next()?.ty)
    }

    pub(super) fn bound_intrinsic_of_value(&self, value: ValueId) -> Option<IntrinsicId> {
        let HirType::Managed(ManagedType::Object(class)) = self.values[value.0 as usize].ty else {
            return None;
        };
        if !crate::hir::is_closure_type(class) {
            return None;
        }
        let info = self.closures.get(closure_index(class))?;
        (info.source == ClosureSource::Bound)
            .then(|| self.bound_intrinsic(info.node))
            .flatten()
    }

    fn bound_intrinsic_shape(
        &self,
        site: NodeId,
        intrinsic: IntrinsicId,
    ) -> Result<(Vec<Field>, Vec<Param>, HirType), Diagnostic> {
        let index = realm_functions::closure_index_of(&self.closures, intrinsic)
            .ok_or_else(|| self.unsupported(site, "a bound builtin without a callable entry"))?;
        let arity = realm_functions::arity(intrinsic);
        let bound = self.arguments_of(site).len().saturating_sub(1).min(arity);
        let mut fields =
            bound_target_fields(HirType::Managed(ManagedType::Object(closure_type(index))));
        fields.extend((0..bound).map(|at| bound_argument_field(at, HirType::Erased)));
        let origin = self.origin(site);
        // The target converts these arguments at invocation. The bound
        // closure retains supplied arguments and forwards both parts raw.
        let params = std::iter::once((
            "this".to_owned(),
            HirType::Managed(ManagedType::Object(TypeId(0))),
        ))
        .chain((bound..arity).map(|at| (format!("arg{at}"), HirType::Erased)))
        .map(|(name, ty)| Param {
            name,
            shape: ParamShape::Ordinary,
            ty,
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        })
        .collect();
        Ok((fields, params, realm_functions::result_type(intrinsic)))
    }

    /// A bound function's own parameters: the closure, then what remains of the
    /// function's after the bound ones, from the signature the checker gives the
    /// `bind` call. Parameter zero's type is the caller's to set.
    fn bound_parameters(
        &mut self,
        site: NodeId,
        result: &nts_semantic_schema::SignatureRecord,
    ) -> Result<Vec<Param>, Diagnostic> {
        let origin = self.origin(site);
        let mut params = vec![Param {
            name: "this".to_owned(),
            shape: ParamShape::Ordinary,
            ty: HirType::Managed(ManagedType::Object(TypeId(0))),
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        }];
        for (name, ty) in self.bound_parameter_types(site, result)? {
            let ty = self
                .represent(ty)
                .ok_or_else(|| self.unrepresentable(site, "a bound function's parameter"))?;
            params.push(Param {
                name,
                shape: ParamShape::Ordinary,
                ty,
                origin: origin.clone(),
                known: Facts::TOP,
                written: None,
            });
        }
        Ok(params)
    }

    /// The bound body's ABI and its uniform entry read the same positional
    /// source types, including the elements of `bind`'s tuple rest.
    pub(super) fn bound_parameter_types(
        &self,
        site: NodeId,
        result: &nts_semantic_schema::SignatureRecord,
    ) -> Result<Vec<(String, TypeId)>, Diagnostic> {
        // `bind`'s own declaration types its result `(...args: A) => R`, so the
        // checker's signature is one rest parameter whose type is the tuple of
        // what remains -- which is exactly that many parameters, one per
        // element. A rest of an array type is not, and is refused.
        let mut remaining: Vec<(String, TypeId)> = Vec::new();
        for parameter in &result.parameters {
            if !parameter.rest {
                remaining.push((parameter.name.clone(), parameter.ty));
                continue;
            }
            let Some(TypeKind::Tuple(elements)) = self
                .snapshot
                .types
                .get(parameter.ty.0 as usize)
                .map(|record| &record.kind)
            else {
                return Err(self.unsupported(
                    site,
                    "a bound function whose remaining parameters end in a rest",
                ));
            };
            for (at, element) in elements.elements.iter().enumerate() {
                remaining.push((format!("{}{at}", parameter.name), *element));
            }
        }
        Ok(remaining)
    }

    /// The body of a bound function ([`ClosureSource::Bound`]): read the
    /// function, the `this` and the bound arguments back, and call the function
    /// through the entry any call of a function value takes, the bound
    /// arguments before its own.
    pub(super) fn lower_bound_function(
        &mut self,
        index: usize,
        info: &ClosureInfo,
    ) -> Result<Func, Diagnostic> {
        let site = info.node;
        if let Some(reason) = info.refusal {
            return Err(self.unsupported(site, reason));
        }
        let (fields, mut params, returns) = self.bound_shape(site)?;
        let (_, name) = closure_names(index);
        let receiver_ty = HirType::Managed(ManagedType::Object(closure_type(index)));
        params[0].ty = receiver_ty.clone();
        let origin = self.origin(site);
        let receiver = self.push(OpKind::Param(0), receiver_ty, origin.clone());
        let mut own = Vec::new();
        for (at, param) in params.iter().enumerate().skip(1) {
            let at = u32::try_from(at).unwrap_or(u32::MAX);
            own.push(self.push(OpKind::Param(at), param.ty.clone(), origin.clone()));
        }
        // The layout first: parameter zero is the closure itself, and
        // materialising it looks its layout up.
        self.layouts
            .push(self.closure_layout(index, fields.clone()));
        if let Some(target) = self
            .bound_intrinsic(site)
            .and_then(|intrinsic| realm_functions::closure_index_of(&self.closures, intrinsic))
        {
            self.demand_intrinsic_layout(target);
        }
        for field in &fields {
            self.materialize(site, &field.ty)?;
        }
        for param in &params {
            self.materialize(site, &param.ty)?;
        }
        let read = |this: &mut Self, at: usize| {
            let field = u32::try_from(at).unwrap_or(u32::MAX);
            this.push(
                OpKind::FieldGet {
                    object: receiver,
                    field,
                },
                fields[at].ty.clone(),
                origin.clone(),
            )
        };
        let function = read(self, 0);
        let this = read(self, 1);
        let mut args = vec![function];
        for at in 2..fields.len() {
            args.push(read(self, at));
        }
        let own_at = args.len();
        args.extend(own);
        let callee_node = self
            .call_site(site)
            .ok_or_else(|| self.unsupported(site, "a `bind` with no callee"))?
            .callee;
        // Inside the raising variant the call is at the raising entry, so a raise
        // goes on to this body's caller; the call has no node to ask. The test
        // after it returns a zero of this body's result, which is what
        // `self.returns` is for: unset, it was `void`, and a bound function
        // returning a number returned nothing (`ReturnType`, invalid HIR).
        let raising = self.raises && self.hierarchy.raising_call_slot.is_some();
        let callee = self.closure_entry(site, callee_node, function, raising)?;
        self.erase_bound_inputs(info, &mut args[own_at..]);
        let sources = self
            .arguments_of(site)
            .into_iter()
            .skip(1)
            .map(|node| (node, self.read_type(node)))
            .collect();
        let mut arguments = UniformArguments::new(sources);
        arguments.bound_prefix = Some(own_at - 1);
        self.argument_sources.insert(site, arguments);
        self.returns = returns.clone();
        let answered = self.call_a_closure_entry(site, callee, Some(this), args, &returns)?;
        let carried = (!matches!(returns, HirType::Void | HirType::Never)).then_some(answered);
        self.terminate(Terminator::Return(carried));
        let mut func = self.finish(name, params, returns, origin, false);
        if let Some(absent) = self
            .bound_intrinsic(site)
            .and_then(realm_functions::result_absent)
        {
            func.result_absent = absent;
        }
        Ok(func)
    }

    /// Whether bound arguments beyond the signature's stored positions cannot
    /// be observed by the actual target. A signature alone is not a proof: its
    /// implementation may have more parameters, a rest, or read `arguments`.
    fn bound_extras_are_ignored(&self, function: ValueId, stored: usize) -> bool {
        let HirType::Managed(ManagedType::Object(class)) = self.values[function.0 as usize].ty
        else {
            return false;
        };
        if !crate::hir::is_closure_type(class) {
            return false;
        }
        let Some(info) = self.closures.get(closure_index(class)) else {
            return false;
        };
        if !matches!(
            info.source,
            ClosureSource::Authored | ClosureSource::Function
        ) {
            return false;
        }
        let declaration = self.implementation_of(the_function_of(self, info.node));
        let kind = self.kind_of(declaration);
        if !matches!(
            kind,
            Some(
                syntax::FUNCTION_DECLARATION | syntax::FUNCTION_EXPRESSION | syntax::ARROW_FUNCTION
            )
        ) || (kind != Some(syntax::ARROW_FUNCTION)
            && !self
                .children(declaration)
                .iter()
                .any(|child| self.kind_of(*child) == Some(syntax::BLOCK)))
        {
            return false;
        }
        let parameters: Vec<_> = parameters_of(self, declaration)
            .into_iter()
            .filter(|parameter| {
                !self
                    .children(*parameter)
                    .iter()
                    .any(|child| self.annotates_this(*child))
            })
            .collect();
        if parameters.len() > stored
            || parameters.iter().any(|parameter| {
                self.children(*parameter)
                    .iter()
                    .any(|child| self.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN))
            })
        {
            return false;
        }
        // Conservative over nested syntax too, including an arrow capturing
        // the target's arguments. Nothing inspects a signature's arity to
        // conclude that these values are unobservable.
        let mut pending = vec![declaration];
        while let Some(node) = pending.pop() {
            if self.kind_of(node) == Some(syntax::IDENTIFIER)
                && self.builtin_binding_at(node)
                    == Some(nts_semantic_schema::BuiltinBinding::Arguments)
            {
                return false;
            }
            pending.extend(self.children(node));
        }
        true
    }

    /// `f.bind(r, ...bound)`: the bound function ([`ClosureSource::Bound`]), its
    /// fields filled here. `r` is the `this` the call writes, `undefined` where
    /// it writes none, lowered as `.call` lowers its own.
    pub(super) fn lower_bind(
        &mut self,
        id: NodeId,
        function: ValueId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let builtin = self.bound_intrinsic(id);
        if let Some(intrinsic) = self.intrinsic_of_value(function)
            && builtin != Some(intrinsic)
        {
            return Err(self.unsupported(id, &format!("binding builtin `{}`", intrinsic.0)));
        }
        if let Some(intrinsic) = builtin
            && self.intrinsic_of_value(function) != Some(intrinsic)
        {
            return Err(self.unsupported(
                id,
                &format!(
                    "binding builtin `{}` without its callable layout",
                    intrinsic.0
                ),
            ));
        }
        let Some(index) = self
            .closures
            .iter()
            .position(|closure| closure.source == ClosureSource::Bound && closure.node == id)
        else {
            return Err(self.unsupported(id, "a `bind` the closure collector did not see"));
        };
        if let Some(reason) = self.closures[index].refusal {
            return Err(self.unsupported(id, reason));
        }
        let (fields, _, _) = self.bound_shape(id)?;
        let stored = fields.len().saturating_sub(2);
        if arguments.len().saturating_sub(1) > stored
            && builtin.is_none()
            && !self.bound_extras_are_ignored(function, stored)
        {
            return Err(self.unsupported(
                id,
                "a `bind` with extra arguments whose target is not a known body that ignores them",
            ));
        }
        let origin = self.origin(id);
        let this = match arguments.first() {
            Some(given) => self.lower_this_argument(*given)?,
            None => self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()),
        };
        let mut bound = Vec::new();
        for (at, argument) in arguments.iter().skip(1).enumerate() {
            if let Some(field) = fields.get(2 + at) {
                let ty = field.ty.clone();
                let value = self.lower_expecting(*argument, &ty)?;
                bound.push(self.coerce(value, &ty, *argument)?);
            } else {
                // Even an ignored value is evaluated once, at bind time and
                // in order, including any exception it throws.
                self.lower_for_its_effects(*argument)?;
            }
        }
        self.used_closures.push(index);
        let object = self.allocate(
            HirType::Managed(ManagedType::Object(closure_type(index))),
            &origin,
        );
        self.field_set(object, 0, function, &origin);
        self.field_set(object, 1, this, &origin);
        for (at, value) in bound.into_iter().enumerate() {
            let field = u32::try_from(2 + at).unwrap_or(u32::MAX);
            self.field_set(object, field, value, &origin);
        }
        self.layouts.push(self.closure_layout(index, fields));
        Ok(object)
    }

    /// Whether a variable holds the function it is declared with for as long as
    /// anything can read it: a `const`, or a `let` the program assigns nowhere
    /// else. A `var` can be read before its declaration runs.
    pub(super) fn holds_its_first_function(&self, declaration: NodeId, name: NodeId) -> bool {
        match self.declaration_kind(declaration) {
            nts_semantic_schema::VariableKind::Const => true,
            nts_semantic_schema::VariableKind::Let => !super::reassigned_anywhere(self, name),
            _ => false,
        }
    }

    /// The representation of a name bound to a `const` arrow, where it is one.
    ///
    /// **The same answer the creating side gives**, which is the whole of why
    /// this exists. A closure's captures are typed twice: the enclosing
    /// function stores the value and takes `self.values[value].ty`, and the
    /// body reads it back and took `type_of(capture.at)` -- the *checker's*
    /// type, which for a captured arrow is its function type and has no layout.
    /// One closure capturing another therefore emitted
    ///
    /// ```text
    ///     field.set %2.0 = %1            managed<closure#0>   the store
    ///     %1 = field.get %0.0            managed<obj#4>       the read
    /// ```
    ///
    /// and the C backend said `an object type with no layout: type 4`. The two
    /// sides' `Field` lists are merged by `collect_layouts`, which the comment
    /// there calls "the check that the two sides agree"; it merged them without
    /// noticing, because a field's *name* and index agreed and only its type did
    /// not.
    ///
    /// Only a name nothing assigns again ([`Self::holds_its_first_function`]):
    /// a slot typed by a closure holds exactly the closure it was typed by,
    /// and the cell of a name given a second function holds each at the name's
    /// own function type (`held_as_a_function`), the checker's type for it.
    ///
    /// **And a nested `function` declaration is the other spelling.** One that
    /// captures is lowered as a closure body ([`not_a_plain_function`](super::not_a_plain_function)), so the
    /// declaration *is* the closure node and there is no initializer to look
    /// through. Without this arm the field was typed at the checker's answer for
    /// the name -- the function type -- while the value stored in it was the
    /// closure object, and `stored_capture` refused the pair by name. A
    /// declaration cannot be reassigned at all, so the `const` argument above
    /// applies to it a fortiori.
    pub(super) fn closure_bound_to(&self, symbol: u32) -> Option<HirType> {
        let declarations = &self.snapshot.symbols.get(symbol as usize)?.declarations;
        let node = match declarations
            .iter()
            .copied()
            .find(|node| self.kind_of(*node) == Some(syntax::FUNCTION_DECLARATION))
        {
            Some(declaration) if self.closures.taken_as_a_closure(declaration) => declaration,
            // A nested declaration that captures nothing is an ordinary function
            // reached by name, and has no closure to be typed at.
            Some(_) => return None,
            None => {
                let declaration = declarations
                    .iter()
                    .copied()
                    .find(|node| self.kind_of(*node) == Some(syntax::VARIABLE_DECLARATION))?;
                let name = self.name_node(declaration)?;
                if !self.holds_its_first_function(declaration, name) {
                    return None;
                }
                // Either way a closure is written: `closure_typed_global` asks
                // the same of a module-scope `const`. Asking for an arrow alone
                // typed a `function` expression's field at the checker's
                // function type while the closure object was stored in it, and
                // `stored_capture` refused the pair, as "a parameter this copy
                // re-typed" where no copy was involved
                // (`blockers/a-function-expression-captured-by-another`).
                let children = self.children(declaration);
                if let Some(initializer) =
                    super::declaration_initializer(&children, name, |at| self.kind_of(at))
                    && let Some(index) = self.realm_closure_index(initializer)
                {
                    return Some(HirType::Managed(ManagedType::Object(closure_type(index))));
                }
                children.into_iter().find(|child| {
                    matches!(
                        self.kind_of(*child),
                        Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
                    )
                })?
            }
        };
        // A refused closure has no layout to name, so this answers `None` and
        // the capture is refused with that closure's own reason rather than
        // with a missing layout.
        let index = self
            .closures
            .iter()
            .position(|closure| closure.node == node && closure.refusal.is_none())?;
        Some(HirType::Managed(ManagedType::Object(closure_type(index))))
    }

    /// Forward to the declaration selected when the value was read. An
    /// instance method reads the receiver passed to the callable entry.
    pub(super) fn lower_wrapper_body(
        &mut self,
        index: usize,
        info: &ClosureInfo,
        (this_argument, forwarded): (Option<ValueId>, Vec<ValueId>),
        params: Vec<Param>,
        return_type: HirType,
    ) -> Result<Func, Diagnostic> {
        let id = info.node;
        let name = closure_body_name(index, info.reads_this);
        let origin = self.origin(id);

        // The name the wrapped function is *emitted* under, which is not
        // always the name written on it: where two modules declare the same
        // one, `Naming` qualifies both apart, and the definition is emitted
        // under the qualified name.
        //
        // Reading the identifier's text instead called a name that does not
        // exist. Nothing said so -- the call was to a function the program
        // does not define, the wrapper was refused for calling something
        // refused, and the wrapper *is* the closure's only method -- so the
        // vtable came out null and the compiled program dereferenced it.
        // `path` has `isPosixPathSeparator` in both `posix.ts` and
        // `win32.ts` and passes it to `normalizeString`, which is exactly
        // this shape.
        if forwarded.len() + 1 + usize::from(this_argument.is_some()) != params.len() {
            return Err(self.unsupported(
                id,
                "a function used as a value whose parameters are not plain names",
            ));
        }
        // **`self.returns` is what a raise path returns a zero of**, and a
        // wrapper has no `return` of its own to set it: the raise test after
        // its call, and a `this` its entry proves (`receive_this`, which can
        // throw a brand check's `TypeError`), each emitted `Return(None)` at
        // the wrapper's type -- `ReturnType { func: "Closure364#call@raises",
        // expected: Float { bits: 64 }, found: None }`, 111 invalid-HIR modules
        // across the corpora from one unset field. Saved and restored, because
        // closures nest.
        let outer = std::mem::replace(&mut self.returns, return_type.clone());
        let forwarded = self.forward_wrapped(id, info, (this_argument, forwarded), &return_type);
        self.returns = outer;
        let call = forwarded?;
        let carried = (!matches!(return_type, HirType::Void)).then_some(call);
        self.terminate(Terminator::Return(carried));
        Ok(self.finish(name, params, return_type, origin, false))
    }

    /// A wrapper's one call, with its raise carried: see
    /// [`Self::lower_wrapper_body`].
    fn forward_wrapped(
        &mut self,
        id: NodeId,
        info: &ClosureInfo,
        (this_argument, forwarded): (Option<ValueId>, Vec<ValueId>),
        return_type: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let (callee, args) = self.wrapped_call(id, info, this_argument, forwarded)?;
        // **A wrapper has to carry its callee's raise too, and nothing did it.**
        // Its body is one call *built* here rather than lowered from source, so
        // `raising_suffix_of` and `test_for_a_raise` -- both keyed on a call node
        // -- never see it. Inside a raising variant the wrapper called the plain
        // function, and the `throw` sailed past the very flag test the dispatch
        // had just set up.
        //
        // `tests/programs/a-callbacks-throw-inside-a-try`'s `call(thrower)` arm is the
        // witness, and its three sibling spellings -- an arrow at the call site,
        // a function expression, an arrow held in a `const` -- were all fine,
        // because those bodies *are* nodes. Four spellings of one construct and
        // only the fourth could see it, which is why that fixture has four.
        let callee = self.wrapper_callee_that_raises(id, info, callee)?;
        let names_a_raising_copy = names_a_raising_copy(&callee);
        let call = self.push(
            OpKind::Call {
                callee,
                args,
                frame: None,
            },
            return_type.clone(),
            origin.clone(),
        );
        if names_a_raising_copy {
            self.emit_the_raise_test(&origin);
        }
        Ok(call)
    }

    /// The callee a wrapper's forwarding call names inside a **raising** variant:
    /// the raising copy where one exists, and a refusal where the callee can raise
    /// and there is none.
    ///
    /// The refusal is what `lower_wanted_closures` turns into the entry that aborts
    /// by name, so a `try` reaching such a wrapper declines loudly rather than losing
    /// the `throw`. A method's raising copy is named by [`Self::wrapped_call`], which
    /// knows the receiver's type and so direct from virtual.
    ///
    /// Outside a raising variant this is the identity, which is what keeps the
    /// ordinary path exactly as it was.
    pub(super) fn wrapper_callee_that_raises(
        &self,
        id: NodeId,
        info: &ClosureInfo,
        callee: Callee,
    ) -> Result<Callee, Diagnostic> {
        if !self.raises {
            return Ok(callee);
        }
        // **The symbol of a declaration, found through the declaration list.** A
        // `FunctionDeclaration` node carries no symbol in this encoding -- its name
        // child does -- so asking the node gave `None` for every wrapper, the test
        // below answered "cannot raise", and the rename never happened. The same
        // trap as a `Parameter` node, two functions over; `thenable_job` reads it
        // this way for the same reason.
        let can_raise = self
            .snapshot
            .symbols
            .iter()
            .position(|record| record.declarations.contains(&info.node))
            .and_then(|at| u32::try_from(at).ok())
            .is_some_and(|symbol| self.throwing.contains(&symbol));
        if !can_raise {
            return Ok(callee);
        }
        // **The implementation's copy, which is the one that exists.** For an
        // overloaded function `info.node` is the first signature -- what the name
        // resolves to -- while copies are keyed by the body built
        // (`eligible_declarations` goes through `implementation_of`), so the lookup
        // missed and every `try` reaching the wrapper aborted by name.
        if info.source == ClosureSource::Function
            && self.raising.contains(&self.implementation_of(info.node))
            && let Callee::Direct(name) = callee
        {
            return Ok(Callee::Direct(format!("{name}{RAISING_SUFFIX}")));
        }
        // A method's is named, direct or by its raising slot, by
        // [`Self::wrapped_call`], which knows the receiver's type. Checked here
        // rather than trusted: a plain callee passed on would let the `throw` end
        // the program from inside a `try` that compiled.
        if matches!(info.source, ClosureSource::Method { .. }) && names_a_raising_copy(&callee) {
            return Ok(callee);
        }
        Err(self.unsupported(
            id,
            "a function used as a value inside a body that carries a `throw` back to its \
             caller, where what it forwards to has no raising copy to call",
        ))
    }

    fn wrapped_call(
        &mut self,
        id: NodeId,
        info: &ClosureInfo,
        this_argument: Option<ValueId>,
        forwarded: Vec<ValueId>,
    ) -> Result<(Callee, Vec<ValueId>), Diagnostic> {
        if matches!(info.source, ClosureSource::Method { .. }) {
            return self.call_method_value(id, this_argument, forwarded);
        }
        if let Some(helper) = self.intrinsic_declared_by(id) {
            return Ok((Callee::External(helper), forwarded));
        }
        let called = self
            .qualified
            .get(&id)
            .cloned()
            .or_else(|| self.static_method_name(id))
            .or_else(|| self.declared_name(id))
            .ok_or_else(|| self.unsupported(id, "a function declaration with no name"))?;
        if let Some(this) = this_argument {
            let mut args = vec![this];
            args.extend(forwarded);
            return Ok((Callee::Direct(receiving_function_name(&called)), args));
        }
        Ok((Callee::Direct(called), forwarded))
    }

    /// The declaration is selected by the read. The call's receiver supplies
    /// only the object whose state the selected body reads.
    fn call_method_value(
        &mut self,
        id: NodeId,
        this_argument: Option<ValueId>,
        forwarded: Vec<ValueId>,
    ) -> Result<(Callee, Vec<ValueId>), Diagnostic> {
        let member = self.implementation_of(id);
        let class = self
            .enclosing_class(member)
            .ok_or_else(|| self.unsupported(id, "a method declared outside a class"))?;
        let owner_name = self.class_name_for(class, None, false)?;
        let key = member_dispatch_key(self, member)
            .ok_or_else(|| self.unsupported(id, "a method declaration with no name"))?;
        let name = format!("{owner_name}#{}", key.emitted_name());
        let (receiver, name) = if let Some(this) = this_argument {
            let receiver = self.receive_method_this(member, this)?;
            (receiver, method_value_entry_name(&name, self.raises))
        } else {
            let owner = self
                .declared_instance_type(class)
                .ok_or_else(|| self.unrepresentable(id, "a method receiver"))?;
            let ty = HirType::Managed(ManagedType::Object(owner));
            let receiver = self.push(OpKind::ConstNull, ty, self.origin(id));
            let name = if self.raises && self.raising.contains(&member) {
                format!("{name}{RAISING_SUFFIX}")
            } else {
                name
            };
            (receiver, name)
        };
        let mut args = vec![receiver];
        args.extend(forwarded);
        Ok((Callee::Direct(name), args))
    }

    /// For instance-method values, the receiver reference's empty pointer
    /// represents the call's undefined. The body checks presence at access.
    pub(super) fn receive_method_this(
        &mut self,
        member: NodeId,
        this: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(member);
        let tag_ty = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(
            OpKind::TagOf { value: this },
            tag_ty.clone(),
            origin.clone(),
        );
        let undefined = self.push(
            OpKind::ConstInt(i128::from(crate::hir::tags::UNDEFINED)),
            tag_ty,
            origin.clone(),
        );
        let missing = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: undefined,
            },
            HirType::Bool,
            origin.clone(),
        );
        let absent = self.new_block();
        let present = self.new_block();
        let ready = self.new_block();
        self.terminate(Terminator::Branch {
            cond: missing,
            then_target: absent,
            then_args: Vec::new(),
            else_target: present,
            else_args: Vec::new(),
        });

        self.switch_to(present);
        let object = self.receive_this(member, this)?;
        let ty = self.values[object.0 as usize].ty.clone();
        self.terminate(Terminator::Jump {
            target: ready,
            args: vec![object],
        });
        self.switch_to(absent);
        let value = self.push(OpKind::ConstNull, ty.clone(), origin.clone());
        self.terminate(Terminator::Jump {
            target: ready,
            args: vec![value],
        });
        self.switch_to(ready);
        Ok(self.push_block_param(ready, ty, origin))
    }

    /// The static closure for a free function or static method.
    pub(super) fn wrapping_closure(&mut self, symbol: SymbolId, at: NodeId) -> Option<ValueId> {
        let record = self.snapshot.symbols.get(symbol.0 as usize)?;
        let index = record.declarations.iter().find_map(|declaration| {
            self.closures.iter().position(|closure| {
                closure.source == ClosureSource::Function && closure.node == *declaration
            })
        })?;
        if self.closures[index].refusal.is_some() {
            return None;
        }
        Some(self.read_method_or_function(index, at))
    }

    /// A member the layout has no slot for: a getter, a method, or neither.
    ///
    /// Both of the first two *look* like a field read in source and are not
    /// storage -- which is why an accessor may not be laid out as a field:
    /// emitting the load would read whatever sits at that offset. The third is
    /// the refusal, which names the member.
    pub(super) fn member_that_is_not_a_field(
        &mut self,
        id: NodeId,
        value: ValueId,
        type_id: TypeId,
        member_name: &str,
    ) -> Result<ValueId, Diagnostic> {
        if member_name == "length"
            && let Some(length) = self.intrinsic_length(id, type_id)
        {
            return Ok(length);
        }
        if let Some(answer) = self.function_name(id, value, type_id, member_name)? {
            return Ok(answer);
        }
        if let Some(callee) = self.accessor_callee(
            id,
            type_id,
            &self.required_access_key(id, member_name)?,
            MethodAccessor::Get,
        )? {
            let ty = self
                .answered_type(id)
                .or_else(|| self.type_of(id))
                .ok_or_else(|| self.unrepresentable(id, "a getter"))?;
            let origin = self.origin(id);
            let read = self.push_an_accessor_call(id, callee, vec![value], ty, origin);
            return self.take_answer(id, read);
        }
        if literal_methods::supplies_method_value(
            self,
            type_id,
            &self.required_access_key(id, member_name)?,
        ) {
            return Err(Diagnostic::error(
                "NTS1001",
                format!(
                    "reading literal method `{member_name}` as a value through another interface \
                    is not supported; call it directly, or read it from the literal's own type"
                ),
                self.location(id),
            ));
        }
        if let Some(bound) = self.method_value(id, value, type_id)? {
            return Ok(bound);
        }
        if let Some(narrowed) = self.through_a_narrowed_class(id, value, type_id, member_name)? {
            return Ok(narrowed);
        }
        // **A fixed-arity tuple's `length` is its arity, folded.** There is
        // nothing to read: the count is in the type, TypeScript gives it the
        // literal number, and every position exists by construction.
        //
        // Reached only where the tuple is laid out as a **struct**, which is what
        // `tuple_representation` gives one whose positions differ in storage
        // width. A uniform tuple represents as an array and its `length` is
        // answered one path earlier, by the array member -- correctly, and at run
        // time, which this is the compile-time half of.
        //
        // **It is here because the struct half had no answer at all**, and that
        // was invisible while a mixed-width *rest* was bound to an array by
        // mistake: `(function(a, b, c, d, e, ...args) { return args.length })
        // (1,2,3,4,5)` gathers an **empty** tuple, which used to reach this path
        // through `Object(ty)` before empty tuples shared array storage. The
        // array representation had been supplying `length` by accident, and
        // fixing the representation published the gap --
        // `test/language/rest-parameters/rest-index.js` -- and a written
        // `const pair: [string, number]` refused on `pair.length` all along,
        // measured on the binary before that fix. So this is a hole the other
        // change uncovered rather than one it made.
        // This fold relies on the flat tuple representation and its admission
        // checks, including refusal of a literal whose element count differs
        // from the layout's position count. Snapshot element kinds and readonly
        // do not certify runtime extent or exclude a writable alias. Carrying
        // those facts must not loosen these checks or authorize a new fold.
        // A variable-extent tuple needs its runtime extent represented before
        // that admission can change.
        // `outcomes/a-variadic-tuple-rest-expanded-as-fixed-arity` records the
        // same missing fact from the other side, where it already costs a program:
        // the rest is expanded as that many parameters and every call of a
        // different length is `CallArgumentCount`, measured as pre-existing.
        if member_name == "length"
            && let Some(positions) = self.fixed_arity_positions(type_id)
        {
            let origin = self.origin(id);
            #[allow(clippy::cast_precision_loss)]
            let count = positions.len() as f64;
            return Ok(self.push(OpKind::ConstFloat(count), HirType::NUMBER, origin));
        }
        Err(self.absent_member(id, type_id, member_name))
    }

    /// `if (x instanceof Sub) x.own`, where `x` is declared at the base.
    ///
    /// The checker narrows `x` to `Sub` inside the guard and says so on the
    /// **node**; the *value* keeps the representation its declaration gave it,
    /// which is a pointer at the base. So the member is looked up in the base's
    /// layout, is not there, and the read refused -- with a sentence about the
    /// base, which is the type the program had already stopped talking about.
    ///
    /// Reported by the React lane, whose reconciler models tag-dependent fibre
    /// fields as a sealed base-class hierarchy: a base-typed field is an 8-byte
    /// `Managed(Object)` where a union of the same classes is a 16-byte `Erased`,
    /// so this is what lets those fields be pointer-sized.
    ///
    /// # Why it goes through the erased pair
    ///
    /// The narrowing is a **downcast**, and the three backends do not agree
    /// about what one costs. C and LLVM need nothing -- `put_bases_first`
    /// guarantees the base is a prefix, so the pointer is already right -- and
    /// the JVM needs a `checkcast`, which is the instruction `Unerase` already
    /// emits. Erasing and reading back is therefore the downcast every backend
    /// already has, rather than a fourth op for a fact three of them state
    /// differently.
    ///
    /// `Absent::Impossible` because the narrowed type is `Sub` and not
    /// `Sub | null`: whatever the declaration allowed, the guard has ruled the
    /// absence out, which is the whole reason the read is licensed here.
    fn through_a_narrowed_class(
        &mut self,
        id: NodeId,
        value: ValueId,
        declared: TypeId,
        member_name: &str,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let receiver = self.children(id).first().copied();
        let Some(HirType::Managed(ManagedType::Object(narrowed))) =
            receiver.and_then(|at| self.type_of(at))
        else {
            return Ok(None);
        };
        if narrowed == declared {
            return Ok(None);
        }
        // Only *down* the chain the program declares, and only for a member the
        // narrowed class really has. A cast to an unrelated type that happens to
        // declare the name is the pointer cast this compiler refuses by name
        // everywhere else.
        let Ok(layout) = self.layout_of(id, narrowed) else {
            return Ok(None);
        };
        if layout
            .index_of_key(&self.required_access_key(id, member_name)?)
            .is_none()
        {
            return Ok(None);
        }
        let mut base = layout.base;
        let mut steps = 0;
        while let Some(at) = base {
            if at == declared {
                let origin = self.origin(id);
                let erased = self.push(
                    OpKind::Erase {
                        value,
                        absent: Absent::Impossible,
                        slots: Absent::Impossible,
                    },
                    HirType::Erased,
                    origin.clone(),
                );
                let cast = self.push(
                    OpKind::unerase(erased),
                    HirType::Managed(ManagedType::Object(narrowed)),
                    origin,
                );
                return self.member_of(id, cast, member_name).map(Some);
            }
            // A bound rather than an algorithm, for the reason `walk::denoted`'s
            // is: a cycle here would be a program this compiler cannot have
            // built, and looping on one is worse than missing the read.
            steps += 1;
            if steps > 16 {
                return Ok(None);
            }
            base = self.layout_of(id, at).ok().and_then(|it| it.base);
        }
        Ok(None)
    }

    pub(super) fn method_value_index(&self, id: NodeId) -> Option<usize> {
        let symbol = self
            .children(id)
            .last()
            .and_then(|member| self.node(*member).symbol)?;
        let record = self.snapshot.symbols.get(symbol.0 as usize)?;
        if !record.flags.contains(SymbolFlags::METHOD) {
            return None;
        }
        record
            .declarations
            .iter()
            .find_map(|&node| self.method_value_of_declaration(node))
    }

    fn method_value_of_declaration(&self, node: NodeId) -> Option<usize> {
        self.method_entry_index(node)
            .filter(|&index| self.closures[index].source.has_call_slot())
    }

    pub(super) fn method_entry_index(&self, node: NodeId) -> Option<usize> {
        let implementation = self.implementation_of(node);
        self.closures.iter().position(|closure| {
            matches!(closure.source, ClosureSource::Method { .. }) && closure.node == implementation
        })
    }

    /// The function object held by the declaration that supplies the member
    /// on the actual receiver. Private names already select their declaration.
    fn method_value(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        owner: TypeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let Some(index) = self.method_value_index(id) else {
            return Ok(None);
        };
        let Some(key) = member_dispatch_key(self, self.closures[index].node)
            .filter(MemberKey::can_be_overridden)
        else {
            return self.read_method_closure(index, id).map(Some);
        };
        let selected = self
            .hierarchy
            .declaring(owner, &key)
            .and_then(|declaring| self.method_closure_in(declaring, &key))
            .unwrap_or(index);
        if self.hierarchy.overridden(owner, &key) {
            return self
                .virtual_method_value(id, receiver, owner, selected, &key)
                .map(Some);
        }
        self.read_method_closure(selected, id).map(Some)
    }

    fn virtual_method_value(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        owner: TypeId,
        fallback: usize,
        key: &MemberKey,
    ) -> Result<ValueId, Diagnostic> {
        let overrides = self.method_value_overrides(owner, key, fallback);
        if overrides.is_empty() {
            return self.read_method_closure(fallback, id);
        }

        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "a method value"))?;
        let origin = self.origin(id);
        let receiver = self.push(
            OpKind::Erase {
                value: receiver,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin.clone(),
        );
        let join = self.new_block();
        let value = self.push_block_param(join, ty.clone(), origin.clone());
        for (index, classes) in overrides {
            let matches = self.push(
                OpKind::InstanceOf {
                    value: receiver,
                    classes,
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let selected = self.new_block();
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond: matches,
                then_target: selected,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(selected);
            self.finish_method_arm(id, index, &ty, join)?;
            self.switch_to(next);
        }
        self.finish_method_arm(id, fallback, &ty, join)?;
        self.switch_to(join);
        Ok(value)
    }

    /// Test the most derived overrides first. The JVM's class test also
    /// matches subclasses, so a shallower test could otherwise hide an
    /// override deeper in the same branch of the hierarchy.
    fn method_value_overrides(
        &self,
        owner: TypeId,
        key: &MemberKey,
        fallback: usize,
    ) -> Vec<(usize, Vec<TypeId>)> {
        let mut arms = std::collections::BTreeMap::new();
        for class in self.classes_under(owner) {
            let Some(declaration) = self.hierarchy.declaring(class, key) else {
                continue;
            };
            let Some(index) = self
                .method_closure_in(declaration, key)
                .filter(|&index| index != fallback)
            else {
                continue;
            };
            arms.entry(declaration)
                .or_insert((index, Vec::new()))
                .1
                .push(class);
        }
        let mut overrides: Vec<_> = arms.into_iter().collect();
        overrides.sort_by_key(|(declaration, _)| {
            std::cmp::Reverse(self.hierarchy.ancestors(*declaration).count())
        });
        overrides.into_iter().map(|(_, arm)| arm).collect()
    }

    fn finish_method_arm(
        &mut self,
        id: NodeId,
        index: usize,
        ty: &HirType,
        join: super::BlockId,
    ) -> Result<(), Diagnostic> {
        let value = self.read_method_closure(index, id)?;
        let value = self.coerce(value, ty, id)?;
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![value],
        });
        Ok(())
    }

    fn method_closure_in(&self, owner: TypeId, key: &MemberKey) -> Option<usize> {
        let class = self.class_declaration_at(owner)?;
        self.closures.iter().position(|closure| {
            matches!(closure.source, ClosureSource::Method { value: true })
                && self.enclosing_class(closure.node) == Some(class)
                && member_dispatch_key(self, closure.node).as_ref() == Some(key)
        })
    }

    pub(super) fn read_method_closure(
        &mut self,
        index: usize,
        id: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(reason) = self.closures[index].refusal {
            return Err(self.unsupported(id, reason));
        }
        Ok(self.read_method_or_function(index, id))
    }

    fn read_method_or_function(&mut self, index: usize, at: NodeId) -> ValueId {
        self.used_closures.push(index);
        self.layouts.push(self.closure_layout(index, Vec::new()));
        let ty = HirType::Managed(ManagedType::Object(closure_type(index)));
        self.push(OpKind::ClosureStatic, ty, self.origin(at))
    }
}

/// Entry for a method called through its function object.
pub(super) fn method_value_entry_name(name: &str, raises: bool) -> String {
    let suffix = if raises { RAISING_SUFFIX } else { "" };
    format!("@methodValue:{name}{suffix}")
}

fn bound_target_fields(function: HirType) -> Vec<Field> {
    [("function", function), ("this", HirType::Erased)]
        .into_iter()
        .map(|(name, ty)| Field {
            name: name.into(),
            ty,
            readonly: true,
            declared_by: None,
            written: None,
        })
        .collect()
}

fn bound_argument_field(at: usize, ty: HirType) -> Field {
    Field {
        name: format!("bound{at}").into(),
        ty,
        readonly: true,
        declared_by: None,
        written: None,
    }
}
