//! A local read whose first test dominates every use of its unboxed payload.

use super::PresenceComparison;
use crate::hir::lower::{
    BlockId, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, ValueId,
    branch_values::Connective, names_a_body, syntax,
};
use nts_semantic_schema::VariableKind;
use rustc_hash::FxHashMap;

pub(in crate::hir::lower) struct LocalPlan {
    initializer: NodeId,
    symbol: u32,
    present_on_true: bool,
    observations: Vec<(NodeId, Observation)>,
}

#[derive(Clone, Copy)]
enum Observation {
    Falsy,
    TypeOf,
    Compare(PresenceComparison),
}

pub(in crate::hir::lower) struct IndexedIf {
    pub then_block: BlockId,
    pub else_block: BlockId,
    pub tests: [BlockId; 2],
    symbol: u32,
    present_on_true: bool,
    value: ValueId,
    observations: FxHashMap<NodeId, ValueId>,
}

impl IndexedIf {
    pub(in crate::hir::lower) fn lower_arm(
        &self,
        builder: &mut FuncBuilder<'_>,
        when: bool,
        lower: impl FnOnce(&mut FuncBuilder<'_>) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        if when == self.present_on_true {
            let previous = builder.bindings.insert(self.symbol, self.value);
            let result = lower(builder);
            builder.bindings.remove(&self.symbol);
            builder
                .bindings
                .extend(previous.map(|value| (self.symbol, value)));
            return result;
        }
        let mut previous = std::mem::take(&mut builder.indexed_observations);
        builder.indexed_observations.clone_from(&previous);
        builder.indexed_observations.extend(&self.observations);
        let result = lower(builder);
        std::mem::swap(&mut builder.indexed_observations, &mut previous);
        result
    }
}

impl FuncBuilder<'_> {
    /// Two adjacent statements in the same list establish the evaluation
    /// order. Only the successful arm may use the payload. On the other arm
    /// every mention must be a pure observation, so it can be answered from
    /// the in-range falsy payload or the missing edge without a payload phi.
    pub(in crate::hir::lower) fn indexed_local_plan(
        &self,
        statement: NodeId,
        branch: NodeId,
    ) -> Option<LocalPlan> {
        if self.probing_cut_writes()
            || self.kind_of(statement) != Some(syntax::VARIABLE_STATEMENT)
            || self.kind_of(branch) != Some(syntax::IF_STATEMENT)
        {
            return None;
        }
        let declarations = self.variable_declarations(statement);
        let [declaration] = declarations.as_slice() else {
            return None;
        };
        let list = self.ancestor(*declaration, syntax::VARIABLE_DECLARATION_LIST)?;
        if VariableKind::from_flags(self.node(list).flags) != VariableKind::Const {
            return None;
        }
        let [Some(name), None, None, Some(initializer)] = self.child_slots::<4>(*declaration)?
        else {
            return None;
        };
        if self.kind_of(name) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = self.node(name).symbol?;
        let children = self.children(branch);
        let [condition, then_arm, else_arms @ ..] = children.as_slice() else {
            return None;
        };
        let (tested, present_on_true) = match self.connective(*condition) {
            Some(Connective::Not(operand)) => (self.through_parentheses(operand), false),
            None => (self.through_parentheses(*condition), true),
            _ => return None,
        };
        if self.kind_of(tested) != Some(syntax::IDENTIFIER)
            || self.node(tested).symbol != Some(symbol)
            || self
                .tested_index(self.through_parentheses(initializer))
                .is_none()
        {
            return None;
        }
        let else_arm = else_arms.first().copied();
        let (present, missing) = if present_on_true {
            (Some(*then_arm), else_arm)
        } else {
            (else_arm, Some(*then_arm))
        };
        let mut observations = Vec::new();
        for &mention in self.snapshot.mentions_of(symbol) {
            if mention == name || mention == tested || self.in_indexed_arm(mention, present, true) {
                continue;
            }
            if !self.in_indexed_arm(mention, missing, false) {
                return None;
            }
            observations.push(self.indexed_local_observation(mention)?);
        }
        Some(LocalPlan {
            initializer,
            symbol: symbol.0,
            present_on_true,
            observations,
        })
    }

    fn in_indexed_arm(&self, mut at: NodeId, arm: Option<NodeId>, through_bodies: bool) -> bool {
        let Some(arm) = arm else { return false };
        loop {
            if at == arm {
                return true;
            }
            let Some(parent) = self.node(at).parent else {
                return false;
            };
            if !through_bodies && names_a_body(self.kind_of(parent)) {
                return false;
            }
            at = parent;
        }
    }

    fn indexed_local_observation(&self, mention: NodeId) -> Option<(NodeId, Observation)> {
        if self.result_is_tested_for_truth(mention) {
            return Some((mention, Observation::Falsy));
        }
        let mut at = self.syntactic_parent(mention)?;
        while self.kind_of(at) == Some(syntax::PARENTHESIZED_EXPRESSION) {
            at = self.syntactic_parent(at)?;
        }
        match self.kind_of(at)? {
            syntax::TYPE_OF_EXPRESSION => Some((at, Observation::TypeOf)),
            syntax::BINARY_EXPRESSION => {
                let [lhs, operator, rhs] = self.children(at)[..] else {
                    return None;
                };
                let (operand, test) =
                    self.indexed_presence_comparison(self.kind_of(operator)?, lhs, rhs)?;
                (self.through_parentheses(operand) == mention)
                    .then_some((at, Observation::Compare(test)))
            }
            _ => None,
        }
    }

    pub(in crate::hir::lower) fn lower_indexed_local(
        &mut self,
        plan: &LocalPlan,
    ) -> Result<IndexedIf, Diagnostic> {
        let read = self
            .begin_tested_index(plan.initializer)
            .expect("a planned index")?;
        let present = self.new_block();
        let missing = self.new_block();
        let in_range = self.new_block();
        let missing_test = self.current;
        let (observations, absent) = self.missing_local_observations(missing, plan);
        self.terminate(Terminator::Branch {
            cond: read.present,
            then_target: in_range,
            then_args: Vec::new(),
            else_target: missing,
            else_args: absent,
        });
        self.switch_to(in_range);
        let value = self.load_tested_index(read)?;
        let condition = self.indexed_truth(plan.initializer, value);
        let truth_test = self.current;
        if observations.is_empty() {
            self.branch_empty(condition, present, missing);
        } else {
            let falsy = self.new_block();
            self.branch_empty(condition, present, falsy);
            self.switch_to(falsy);
            let args = self.falsy_local_observations(plan, value, condition)?;
            self.terminate(Terminator::Jump {
                target: missing,
                args,
            });
        }
        let (then_block, else_block) = if plan.present_on_true {
            (present, missing)
        } else {
            (missing, present)
        };
        Ok(IndexedIf {
            then_block,
            else_block,
            tests: [missing_test, truth_test],
            symbol: plan.symbol,
            present_on_true: plan.present_on_true,
            value,
            observations,
        })
    }

    fn missing_local_observations(
        &mut self,
        missing: BlockId,
        plan: &LocalPlan,
    ) -> (FxHashMap<NodeId, ValueId>, Vec<ValueId>) {
        let mut observations = FxHashMap::default();
        let mut args = Vec::new();
        for &(at, observation) in &plan.observations {
            let (kind, ty) = match observation {
                Observation::Falsy => (OpKind::ConstBool(false), HirType::Bool),
                Observation::Compare(test) => {
                    (OpKind::ConstBool(test.on_undefined()), HirType::Bool)
                }
                Observation::TypeOf => (
                    OpKind::ConstString("undefined".into()),
                    HirType::Managed(ManagedType::String),
                ),
            };
            let origin = self.origin(at);
            args.push(self.push(kind, ty.clone(), origin.clone()));
            observations.insert(at, self.push_block_param(missing, ty, origin));
        }
        (observations, args)
    }

    fn falsy_local_observations(
        &mut self,
        plan: &LocalPlan,
        value: ValueId,
        condition: ValueId,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        plan.observations
            .iter()
            .map(|&(at, observation)| match observation {
                Observation::Falsy => Ok(condition),
                Observation::Compare(test) => {
                    Ok(self.compare_indexed_presence(at, plan.initializer, value, test))
                }
                Observation::TypeOf => self.typeof_loaded(at, plan.initializer, value),
            })
            .collect()
    }

    pub(in crate::hir::lower) fn condition_observes_index(&self, condition: NodeId) -> bool {
        if self.indexed_observations.is_empty() {
            return false;
        }
        let mut pending = vec![condition];
        while let Some(at) = pending.pop() {
            if self.indexed_observations.contains_key(&at) {
                return true;
            }
            pending.extend(self.node(at).children.iter().copied());
        }
        false
    }
}
