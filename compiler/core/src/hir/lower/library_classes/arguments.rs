//! What an application may hand a provider's body.
//!
//! A provider was compiled against its own parameters: it tells the arms of
//! `PlainTime | PlainTimeLike | string` apart by class and by `typeof`, and
//! reads a record through the layout its parameter declares. An erased
//! parameter carries any value there, so an object of another layout, or an
//! `any` the checker let through, would be read as something it is not. Such an
//! argument is refused here, where the application gives it. A parameter with a
//! representation of its own needs less: `coerce` already asks a record's
//! layout there, or the callee is copied for the argument's.

use nts_semantic_schema::{TypeId, TypeKind};

use super::super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, ValueId, class_symbol, describe,
    representation,
};

/// One thing a value can be, as a provider's guards tell them apart.
#[derive(Clone, PartialEq, Eq)]
enum Arm {
    /// `any`, `unknown` or `object`: nothing is known of the value.
    Unchecked,
    Undefined,
    Null,
    Object(TypeId),
    /// Every scalar and managed value with a representation of its own.
    Value(HirType),
}

impl FuncBuilder<'_> {
    /// Whether `value` is one the provider's parameter at `at` declares.
    /// `argument` is the value with its checked type, or `None` where the
    /// application gave the parameter nothing.
    pub(in crate::hir::lower) fn library_argument(
        &mut self,
        (call, at): (NodeId, usize),
        want: Option<&HirType>,
        argument: Option<(NodeId, Option<TypeId>, ValueId)>,
    ) -> Result<(), Diagnostic> {
        if self.linked_arity(call).is_none() {
            return Ok(());
        }
        let Some((ty, optional, _)) = self.effective_parameters(call).get(at).copied() else {
            return Ok(());
        };
        let Some(ty) = ty else { return Ok(()) };
        let mut declared = self.library_arms(ty);
        if optional || self.declared_default(call, at).is_some() {
            declared.push(Arm::Undefined);
        }
        let (id, given) = match argument {
            Some((node, ty, value)) => (node, self.arms_given(ty, value)),
            None => (call, vec![Arm::Undefined]),
        };
        let erased = want.is_none_or(|want| *want == HirType::Erased);
        for arm in given {
            if self.takes_arm(id, &declared, &arm, erased) {
                continue;
            }
            let given = match &arm {
                Arm::Unchecked => "a value of type `any`".to_owned(),
                Arm::Undefined => "`undefined`".to_owned(),
                Arm::Null => "`null`".to_owned(),
                Arm::Object(ty) if crate::hir::is_closure_type(*ty) => "a function".to_owned(),
                Arm::Object(ty) => self.type_in_a_message(*ty),
                Arm::Value(value) => self.element_in_a_message(value),
            };
            let wanted = describe(self.snapshot, ty);
            return Err(self.unsupported(
                id,
                &format!("{given} given to a library method that reads it as {wanted}"),
            ));
        }
        Ok(())
    }

    /// What the argument can be: its representation, where that says, and
    /// otherwise the arms of its checked type. A pointer does not say whether
    /// it may be absent, so its type does.
    fn arms_given(&self, checked: Option<TypeId>, value: ValueId) -> Vec<Arm> {
        let mut arms = checked.map_or_else(|| vec![Arm::Unchecked], |ty| self.library_arms(ty));
        let known = match &self.values[value.0 as usize].ty {
            HirType::Erased | HirType::PossiblyUndefined(_) => return arms,
            HirType::Managed(ManagedType::Object(ty)) => Arm::Object(*ty),
            value => Arm::Value(value.clone()),
        };
        arms.retain(|arm| matches!(arm, Arm::Undefined | Arm::Null));
        arms.push(known);
        arms
    }

    fn library_arms(&self, ty: TypeId) -> Vec<Arm> {
        let ty = self.class_behind(self.stated(ty));
        match &self.snapshot.types[ty.0 as usize].kind {
            TypeKind::Union(arms) => arms
                .iter()
                .flat_map(|arm| self.library_arms(*arm))
                .collect(),
            TypeKind::Undefined | TypeKind::Void => vec![Arm::Undefined],
            TypeKind::Null => vec![Arm::Null],
            _ => vec![match representation(self.snapshot, ty) {
                Some(HirType::Managed(ManagedType::Object(ty))) => Arm::Object(ty),
                None | Some(HirType::Erased) => Arm::Unchecked,
                Some(value) => Arm::Value(value),
            }],
        }
    }

    fn takes_arm(&mut self, id: NodeId, declared: &[Arm], given: &Arm, erased: bool) -> bool {
        declared.iter().any(|arm| match (arm, given) {
            (Arm::Unchecked, _) => true,
            (Arm::Object(wanted), Arm::Object(held)) => {
                if self.is_callable(*held) || self.is_callable(*wanted) {
                    self.is_callable(*held) && self.is_callable(*wanted)
                } else {
                    !erased || self.is_laid_out_as(id, *held, *wanted)
                }
            }
            (Arm::Value(wanted), Arm::Value(held)) => {
                wanted == held || (is_a_number(wanted) && is_a_number(held))
            }
            _ => arm == given,
        })
    }

    fn is_callable(&self, ty: TypeId) -> bool {
        crate::hir::is_closure_type(ty) || self.is_a_signature(ty)
    }

    /// Whether an object of type `held` can be read as `wanted`: an instance of
    /// the class, or a record that begins with every field the type declares.
    fn is_laid_out_as(&mut self, id: NodeId, held: TypeId, wanted: TypeId) -> bool {
        if held == wanted {
            return true;
        }
        let (held, wanted) = (self.class_behind(held), self.class_behind(wanted));
        if class_symbol(self.snapshot, wanted).is_some() {
            return self.extends(held, wanted);
        }
        // A type with no field of its own says nothing a guard could check.
        self.layout_of(id, wanted)
            .is_ok_and(|layout| !layout.fields.is_empty())
            && self.not_a_prefix(id, held, wanted).is_none()
    }
}

const fn is_a_number(ty: &HirType) -> bool {
    matches!(ty, HirType::Int { .. } | HirType::Float { .. })
}
