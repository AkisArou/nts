//! Host reach in the module-cut write walk. Until #1590 establishes which
//! authored callables the host can reach, retain the existing module-cut rule:
//! a host edge contributes no additional binding writes. Replay still visits
//! the operands, authored calls and known callback bodies that it can resolve.

use super::super::{Callee, Diagnostic, FuncBuilder, HirType, NodeId, ValueId, syntax};
use nts_semantic_schema::BuiltinBinding;

pub(super) fn unresolved_dispatch(callee: &Callee, closure: Option<usize>) -> bool {
    match callee {
        Callee::Native(_) => true,
        Callee::Closure { .. } => closure.is_none(),
        // Truncation writes the array's length. Releasing dropped managed
        // elements can reach foreign releases through their contents.
        Callee::External(name) => name == "nts_array_set_length_ref",
        Callee::Direct(_) | Callee::Virtual { .. } => false,
    }
}

impl FuncBuilder<'_> {
    /// The checked global object is supplied by the host. Executable lowering
    /// retains its refusal for a read for which it has no runtime binding.
    pub(in crate::hir::lower) fn probe_host_global_read(
        &mut self,
        at: NodeId,
        receiver: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes()
            || self.builtin_binding_at(self.through_assertions(receiver))
                != Some(BuiltinBinding::GlobalThis)
        {
            return None;
        }
        Some((|| {
            self.evaluate_selected_member_key(at)?;
            Ok(self.opaque_host_result(at))
        })())
    }

    /// The direct-call resolver has selected a native declaration. Failure to
    /// represent its ABI need not stop the replay of its argument expressions
    /// or the statements that follow it.
    pub(in crate::hir::lower) fn probe_host_call_without_abi(
        &mut self,
        at: NodeId,
        declaration: Option<NodeId>,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes()
            || declaration
                .is_none_or(|decl| self.node(decl).flags & syntax::NODE_FLAGS_AMBIENT == 0)
        {
            return None;
        }
        Some((|| {
            for &argument in arguments {
                self.lower_for_its_effects(argument)?;
            }
            let result = self.opaque_host_result(at);
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(at));
            }
            Ok(result)
        })())
    }

    fn opaque_host_result(&mut self, at: NodeId) -> ValueId {
        let ty = self.type_of(at).unwrap_or(HirType::Erased);
        self.unknown_cut_value(at, ty)
    }
}
