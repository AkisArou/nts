//! The methods of a `Set` that take another collection of keys: `union`,
//! `intersection`, `difference`, `symmetricDifference`, `isSubsetOf`,
//! `isSupersetOf` and `isDisjointFrom`.
//!
//! Each is a walk of one table that asks the other, so it is built of the walk
//! `for...of` takes and the table's own `has`, `add` and `delete`, and every
//! backend has it. The other collection is a `Set` or a `Map`, whose keys it
//! is. A program's own set-like object, whose `has` and `keys` are calls the
//! program can see, is refused by name.
//!
//! **A key is hashed as what it is, not as the table it is asked of.** The two
//! collections may hold keys of different types, so a call is told the kind of
//! the key it is handed (`hir::tables`), which the table compares with its own.

use super::{
    Absent, BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin,
    Step, Terminator, ValueId, Walk,
};

/// A table and the type its keys are read at.
#[derive(Clone)]
struct Keys {
    table: ValueId,
    key: HirType,
}

/// The call being lowered, and where its operations say they come from.
struct Site<'a> {
    id: NodeId,
    origin: &'a Origin,
}

impl FuncBuilder<'_> {
    /// The method `name` of the `Set` `receiver`, or `None` where it is not one
    /// of these.
    pub(super) fn lower_set_operation(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        let operation = match name {
            "union" => Self::set_union,
            "intersection" => Self::set_intersection,
            "difference" => Self::set_difference,
            "symmetricDifference" => Self::set_symmetric_difference,
            "isSubsetOf" => Self::set_is_subset,
            "isSupersetOf" => Self::set_is_superset,
            "isDisjointFrom" => Self::set_is_disjoint,
            _ => return None,
        };
        Some(
            self.set_operands(id, receiver, name, arguments)
                .and_then(|[this, other]| {
                    let origin = self.origin(id);
                    let site = Site {
                        id,
                        origin: &origin,
                    };
                    operation(self, &site, &this, &other)
                }),
        )
    }

    fn set_operands(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Result<[Keys; 2], Diagnostic> {
        let [argument] = arguments else {
            return Err(self.unsupported(id, &format!("`Set#{name}` of other than one set")));
        };
        let other = self.lower_expression(*argument)?;
        let keys = |builder: &Self, table: ValueId| match &builder.values[table.0 as usize].ty {
            HirType::Managed(ManagedType::Set(key) | ManagedType::Map(key, _)) => Some(Keys {
                table,
                key: (**key).clone(),
            }),
            _ => None,
        };
        match (keys(self, receiver), keys(self, other)) {
            (Some(this), Some(other)) => {
                for table in [receiver, other.table] {
                    self.holds_only_its_own(*argument, table, &format!("`Set#{name}`"))?;
                }
                Ok([this, other])
            }
            _ => Err(self.unsupported(
                *argument,
                &format!(
                    "`Set#{name}` of a set-like object, whose `has` and `keys` the program declares"
                ),
            )),
        }
    }

    /// Refuse `what`, which copies out of `table`, where this function has put a
    /// member or a value in it that is not of the type `table` is read at,
    /// through a wider name for it. A read of one stops the program, and the
    /// copy would be one more collection to stop at.
    pub(super) fn holds_only_its_own(
        &self,
        id: NodeId,
        table: ValueId,
        what: &str,
    ) -> Result<(), Diagnostic> {
        let own: Vec<&HirType> = match &self.values[table.0 as usize].ty {
            HirType::Managed(ManagedType::Set(key)) => vec![&**key],
            HirType::Managed(ManagedType::Map(key, value)) => vec![&**key, &**value],
            _ => return Ok(()),
        };
        let wider = |name: ValueId| matches!(self.values[name.0 as usize].kind, OpKind::Convert(held) if held == table);
        let fits = |value: ValueId, own: &HirType| match self.values[value.0 as usize].kind {
            OpKind::Erase { value, .. } => self.values[value.0 as usize].ty == *own,
            _ => false,
        };
        let foreign = self.values.iter().any(|value| {
            let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &value.kind
            else {
                return false;
            };
            matches!(name.as_str(), "nts_set_add" | "nts_map_set")
                && args.first().is_some_and(|&name| wider(name))
                && !args[1..]
                    .iter()
                    .zip(&own)
                    .all(|(&given, own)| *own == &HirType::Erased || fits(given, own))
        });
        if foreign {
            return Err(self.unsupported(
                id,
                &format!(
                    "{what} of a collection this function also puts values of another type in"
                ),
            ));
        }
        Ok(())
    }

    /// This set's members, then the other's that are not among them.
    fn set_union(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let result = self.new_result_set(site)?;
        for from in [this, other] {
            self.each_key(site, from, |lower, key| {
                lower.add_key(site, result, key, &from.key);
            })?;
        }
        Ok(result)
    }

    /// The members of both, in the order of the one with fewer.
    fn set_intersection(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let result = self.new_result_set(site)?;
        self.by_the_smaller(site, this, other, |lower, walked, asked| {
            lower.each_key(site, walked, |lower, key| {
                let found = lower.has_key(site, asked, key, &walked.key);
                lower.only_if(found, |lower| {
                    lower.add_key(site, result, key, &walked.key);
                });
            })
        })?;
        Ok(result)
    }

    /// This set's members that are not among the other's.
    fn set_difference(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let result = self.new_result_set(site)?;
        self.each_key(site, this, |lower, key| {
            let found = lower.has_key(site, other, key, &this.key);
            let missing = lower.not(found, site.origin);
            lower.only_if(missing, |lower| {
                lower.add_key(site, result, key, &this.key);
            });
        })?;
        Ok(result)
    }

    /// The members of one and not both: this set's, less the other's, then the
    /// other's that are new.
    fn set_symmetric_difference(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let result = self.set_difference(site, this, other)?;
        self.each_key(site, other, |lower, key| {
            let found = lower.has_key(site, this, key, &other.key);
            let missing = lower.not(found, site.origin);
            lower.only_if(missing, |lower| {
                lower.add_key(site, result, key, &other.key);
            });
        })?;
        Ok(result)
    }

    fn set_is_subset(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        self.keys_are_all_in(site, this, other)
    }

    fn set_is_superset(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        self.keys_are_all_in(site, other, this)
    }

    /// Whether every key of `inner` is one of `outer`'s: never where it has
    /// more of them.
    fn keys_are_all_in(
        &mut self,
        site: &Site<'_>,
        inner: &Keys,
        outer: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let fits = self.no_more_keys(site, inner, outer);
        let answer = self.answer_that(site, HirType::Bool);
        let (merge, ask) = (answer.merge, self.new_block());
        let refused = self.push(OpKind::ConstBool(false), HirType::Bool, site.origin.clone());
        self.terminate(Terminator::Branch {
            cond: fits,
            then_target: ask,
            then_args: Vec::new(),
            else_target: merge,
            else_args: vec![refused],
        });
        self.switch_to(ask);
        let every = self.every_key(site, inner, outer, true)?;
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![every],
        });
        self.switch_to(merge);
        Ok(answer.value)
    }

    /// Whether no key is in both, asked of the one with fewer.
    fn set_is_disjoint(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let answer = self.answer_that(site, HirType::Bool);
        let fits = self.no_more_keys(site, this, other);
        let (first, second) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond: fits,
            then_target: first,
            then_args: Vec::new(),
            else_target: second,
            else_args: Vec::new(),
        });
        for (block, walked, asked) in [(first, this, other), (second, other, this)] {
            self.switch_to(block);
            let every = self.every_key(site, walked, asked, false)?;
            self.terminate(Terminator::Jump {
                target: answer.merge,
                args: vec![every],
            });
        }
        self.switch_to(answer.merge);
        Ok(answer.value)
    }

    /// `body` with the smaller of the two as the one to walk: this set where
    /// they are the same size.
    fn by_the_smaller(
        &mut self,
        site: &Site<'_>,
        this: &Keys,
        other: &Keys,
        mut body: impl FnMut(&mut Self, &Keys, &Keys) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let fits = self.no_more_keys(site, this, other);
        let (first, second, merge) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond: fits,
            then_target: first,
            then_args: Vec::new(),
            else_target: second,
            else_args: Vec::new(),
        });
        for (block, walked, asked) in [(first, this, other), (second, other, this)] {
            self.switch_to(block);
            body(self, walked, asked)?;
            self.terminate(Terminator::Jump {
                target: merge,
                args: Vec::new(),
            });
        }
        self.switch_to(merge);
        Ok(())
    }

    fn no_more_keys(&mut self, site: &Site<'_>, left: &Keys, right: &Keys) -> ValueId {
        let [lhs, rhs] = [left, right].map(|keys| {
            self.push(
                OpKind::Length(keys.table),
                HirType::NUMBER,
                site.origin.clone(),
            )
        });
        self.push(
            OpKind::Binary {
                op: BinOp::Le,
                lhs,
                rhs,
            },
            HirType::Bool,
            site.origin.clone(),
        )
    }

    fn answer_that(&mut self, site: &Site<'_>, ty: HirType) -> Answer {
        let merge = self.new_block();
        Answer {
            merge,
            value: self.push_block_param(merge, ty, site.origin.clone()),
        }
    }

    /// The empty set the call answers, at its own type.
    fn new_result_set(&mut self, site: &Site<'_>) -> Result<ValueId, Diagnostic> {
        let Some(ty @ HirType::Managed(ManagedType::Set(_))) = self.type_of(site.id) else {
            return Err(self.unrepresentable(site.id, "the set a `Set` method answers"));
        };
        let kind = self.push(
            OpKind::ConstFloat(f64::from(crate::hir::tables::key_kind_of_table(&ty))),
            HirType::NUMBER,
            site.origin.clone(),
        );
        Ok(self.push(
            OpKind::Call {
                callee: Callee::External("nts_set_new".to_owned()),
                args: vec![kind],
                frame: None,
            },
            ty,
            site.origin.clone(),
        ))
    }

    /// Each key of a table, erased, in the order the table holds them.
    fn each_key(
        &mut self,
        site: &Site<'_>,
        keys: &Keys,
        body: impl FnOnce(&mut Self, ValueId),
    ) -> Result<(), Diagnostic> {
        self.walk_keys(site, keys, &[], |lower, key, _| body(lower, key))
    }

    /// Whether every key of `walked` is in `asked`, or with `within` false
    /// whether none is. The walk stops at the first that answers.
    fn every_key(
        &mut self,
        site: &Site<'_>,
        walked: &Keys,
        asked: &Keys,
        within: bool,
    ) -> Result<ValueId, Diagnostic> {
        let holds = self.synthetic_symbol();
        let yes = self.push(OpKind::ConstBool(true), HirType::Bool, site.origin.clone());
        self.bindings.insert(holds, yes);
        self.walk_keys(site, walked, &[holds], |lower, key, record| {
            let found = lower.has_key(site, asked, key, &walked.key);
            let still = lower.bindings[&holds];
            let no = lower.push(OpKind::ConstBool(false), HirType::Bool, site.origin.clone());
            lower.bindings.insert(holds, no);
            let reached = lower.carried_now(&record.carried);
            lower.bindings.insert(holds, still);
            let next = lower.new_block();
            let (exit, _) = lower.exit_of(record.depth);
            let ((then_target, then_args), (else_target, else_args)) = if within {
                ((next, Vec::new()), (exit, reached))
            } else {
                ((exit, reached), (next, Vec::new()))
            };
            lower.terminate(Terminator::Branch {
                cond: found,
                then_target,
                then_args,
                else_target,
                else_args,
            });
            lower.switch_to(next);
        })?;
        Ok(self.bindings[&holds])
    }

    fn walk_keys(
        &mut self,
        site: &Site<'_>,
        keys: &Keys,
        carried: &[u32],
        body: impl FnOnce(&mut Self, ValueId, &super::Loop),
    ) -> Result<(), Diagnostic> {
        let walk = Walk::Table {
            read: "nts_map_key_at",
            element: keys.key.clone(),
            absent: super::Absent::Impossible,
        };
        let (table, cursor, _) = self.walk_start(&walk, keys.table, site.origin)?;
        let cursor =
            cursor.ok_or_else(|| self.unsupported(site.id, "a table walk with no cursor"))?;
        let carried: Vec<u32> = std::iter::once(cursor)
            .chain(carried.iter().copied())
            .collect();
        let record = self.begin_loop(site.id, &carried, true, site.origin)?;
        let at = self.bindings[&cursor];
        let more = self.walk_condition(&walk, at, table, site.origin)?;
        self.test_loop(more, &record);
        self.switch_to(record.body);
        let key = self.walk_element(&walk, table, at, None, site.origin)?;
        // A key that may be absent is held erased, so a typed one is not.
        let key = self.erased(key, Absent::Impossible, site.origin);
        body(self, key, &record);
        self.end_loop(
            &record,
            Step::Walk {
                cursor,
                walk,
                sequence: table,
            },
        )
    }

    /// `body` where `cond` holds, and nothing otherwise.
    fn only_if(&mut self, cond: ValueId, body: impl FnOnce(&mut Self)) {
        let (then, after) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond,
            then_target: then,
            then_args: Vec::new(),
            else_target: after,
            else_args: Vec::new(),
        });
        self.switch_to(then);
        body(self);
        self.terminate(Terminator::Jump {
            target: after,
            args: Vec::new(),
        });
        self.switch_to(after);
    }

    fn not(&mut self, operand: ValueId, origin: &Origin) -> ValueId {
        self.push(
            OpKind::Unary {
                op: super::UnOp::Not,
                operand,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    fn has_key(&mut self, site: &Site<'_>, asked: &Keys, key: ValueId, held: &HirType) -> ValueId {
        self.keyed_call(
            "nts_map_has",
            &keyed_as(held),
            vec![asked.table, key],
            HirType::Bool,
            site.origin.clone(),
        )
    }

    fn add_key(&mut self, site: &Site<'_>, table: ValueId, key: ValueId, held: &HirType) {
        self.keyed_call(
            "nts_set_add",
            &keyed_as(held),
            vec![table, key],
            HirType::Void,
            site.origin.clone(),
        );
    }
}

/// Where two ways to one answer meet.
struct Answer {
    merge: super::BlockId,
    value: ValueId,
}

/// A table of `held` keys, whose kind a call that is handed one is told.
fn keyed_as(held: &HirType) -> HirType {
    HirType::Managed(ManagedType::Set(Box::new(held.clone())))
}
