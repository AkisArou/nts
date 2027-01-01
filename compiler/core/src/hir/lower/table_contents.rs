//! What `new Map(contents)`, `new Set(contents)` and `Object.fromEntries` put
//! in the table they make.
//!
//! Each takes any iterable, and an insertion has no effect a program can see
//! before the table is answered. So the contents are read by the way that costs
//! least for what they are, in the order the language reads them:
//!
//! * **Pairs written out**, `[[k, v], ...]`: each half goes to the table from
//!   where it is written, and no pair is ever built.
//! * **An array**: a counted loop over its elements.
//! * **Anything else** a `for...of` walks: another table, a string, a
//!   generator, a type with `[Symbol.iterator]`, or the `keys`, `values` or
//!   `entries` of one.
//!
//! Every way ends in what `m.set(k, v)`, `s.add(v)` or `o[k] = v` calls
//! (`table_methods`, `property_keys`).

use nts_semantic_schema::{SymbolId, syntax};

use super::{
    Absent, ArrayFill, BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId,
    OpKind, Origin, Pair, Step, Terminator, TypeId, TypeKind, ValueId, Walk, property_keys,
    walks_pairs,
};

/// The most written-out pairs inserted one by one. An insertion is inlined
/// where it is written, so a longer literal is stored in two columns and
/// inserted by one loop.
const INSERTED_IN_PLACE: usize = 8;

/// The table being filled: the expression that makes it, its value and its
/// type, which decide how it is inserted into.
#[derive(Clone, Copy)]
struct Filling<'a> {
    at: NodeId,
    table: ValueId,
    ty: &'a HirType,
}

impl<'a> Filling<'a> {
    /// Whether an element is a `[key, value]` pair, as a `Set`'s is not.
    fn takes_pairs(self) -> bool {
        !matches!(self.ty, HirType::Managed(ManagedType::Set(_)))
    }

    /// Whether its keys are property keys, which an insertion converts.
    fn is_a_record(self) -> bool {
        matches!(self.ty, HirType::Managed(ManagedType::Table(_, _)))
    }

    /// The types its two halves are read back at: a `Map`'s key and value, a
    /// `Set`'s member twice, which is what its `entries()` holds, and a
    /// record's value beside a key that may be anything until it is converted.
    fn halves(self) -> [&'a HirType; 2] {
        match self.ty {
            HirType::Managed(ManagedType::Map(key, value)) => [key, value],
            HirType::Managed(ManagedType::Table(_, value)) => [&HirType::Erased, value],
            HirType::Managed(ManagedType::Set(member)) => [member, member],
            _ => unreachable!("only a table is filled"),
        }
    }
}

/// One column of a long literal: its array, or its elements before they have
/// one.
struct Column {
    element: HirType,
    values: Vec<ValueId>,
}

impl FuncBuilder<'_> {
    /// `new Map()` and `new Set()`.
    ///
    /// The table is one runtime struct, so what the constructor carries is
    /// which hash and comparison to build it with -- decided here, from the
    /// static key type, and never asked again.
    pub(super) fn lower_new_table(
        &mut self,
        id: NodeId,
        ty: &HirType,
        key: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let contents = self.arguments_of(id).first().copied();
        let wider = self.widened_unchecked_map(id);
        let table_type = wider.as_ref().unwrap_or(ty);
        let is_a_map = matches!(table_type, HirType::Managed(ManagedType::Map(_, _)));
        let kind = wider.as_ref().map_or_else(
            || crate::hir::tables::key_kind(key),
            crate::hir::tables::key_kind_of_table,
        );
        let origin = self.origin(id);
        let kind = self.push(
            OpKind::ConstFloat(f64::from(kind)),
            HirType::NUMBER,
            origin.clone(),
        );
        let table = self.push(
            OpKind::Call {
                callee: Callee::External(
                    if is_a_map {
                        "nts_map_new"
                    } else {
                        "nts_set_new"
                    }
                    .to_owned(),
                ),
                args: vec![kind],
                frame: None,
            },
            table_type.clone(),
            origin.clone(),
        );
        // No contents, and the two values that mean none.
        let Some(contents) = contents.filter(|&node| !self.is_a_written_absence(node)) else {
            return Ok(table);
        };
        let filling = Filling {
            at: id,
            table,
            ty: table_type,
        };
        self.fill_table_from(contents, filling, &origin)?;
        Ok(if table_type == ty {
            table
        } else {
            self.collection_view(id, table, ty.clone())
        })
    }

    /// Recover the two inferred columns of a mixed JavaScript literal when
    /// every use of its identity can operate on the actual tagged entries.
    /// The allocation and each operation use the same widened view.
    pub(super) fn widened_unchecked_map(&self, receiver: NodeId) -> Option<HirType> {
        let receiver = self.through_parentheses(receiver);
        if !self.in_unchecked_javascript(receiver) {
            return None;
        }
        let allocation = if self.kind_of(receiver) == Some(syntax::IDENTIFIER) {
            let symbol = self.node(receiver).symbol?;
            self.unchecked_map_binding(symbol)?.1
        } else {
            receiver
        };
        if self.kind_of(allocation) != Some(syntax::NEW_EXPRESSION) {
            return None;
        }
        let HirType::Managed(ManagedType::Map(mut key, mut value)) =
            self.represent(*self.snapshot.node_types.get(&allocation)?)?
        else {
            return None;
        };
        let [contents] = self.arguments_of(allocation).try_into().ok()?;
        let pairs = self.written_pairs(contents)?;
        let mut changed = false;
        for pair in pairs {
            for (part, slot) in pair.into_iter().zip([&mut key, &mut value]) {
                let Some(have) = self.read_type(part).and_then(|ty| self.represent(ty)) else {
                    continue;
                };
                if **slot != HirType::Erased && super::coercion::different_value_kinds(&have, slot)
                {
                    **slot = HirType::Erased;
                    changed = true;
                }
            }
        }
        (changed && self.unchecked_map_uses_fit(allocation, &value))
            .then_some(HirType::Managed(ManagedType::Map(key, value)))
    }

    fn unchecked_map_binding(&self, symbol: SymbolId) -> Option<(NodeId, NodeId)> {
        let [declaration] = self
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .as_slice()
        else {
            return None;
        };
        if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION) {
            return None;
        }
        let [Some(name), _, _, Some(initializer)] = self.child_slots::<4>(*declaration)? else {
            return None;
        };
        Some((name, self.through_parentheses(initializer)))
    }

    fn unchecked_map_uses_fit(&self, allocation: NodeId, value: &HirType) -> bool {
        let Some((at, parent)) = self.unchecked_map_use(allocation) else {
            return false;
        };
        if self.kind_of(parent) != Some(syntax::VARIABLE_DECLARATION) {
            return self.unchecked_map_observation(at, parent, value);
        }
        let Some(symbol) = self
            .name_node(parent)
            .and_then(|name| self.node(name).symbol)
        else {
            return false;
        };
        let Some((name, initializer)) = self.unchecked_map_binding(symbol) else {
            return false;
        };
        initializer == allocation
            && !self.snapshot.modules.iter().any(|module| {
                module
                    .exports
                    .iter()
                    .any(|(_, exported)| self.denoted_symbol(*exported) == symbol)
            })
            && self.snapshot.mentions_of(symbol).iter().all(|&use_| {
                use_ == name
                    || self.unchecked_map_use(use_).is_some_and(|(at, parent)| {
                        self.unchecked_map_observation(at, parent, value)
                    })
            })
    }

    fn unchecked_map_use(&self, mut at: NodeId) -> Option<(NodeId, NodeId)> {
        let mut parent = self.syntactic_parent(at)?;
        while self.kind_of(parent) == Some(syntax::PARENTHESIZED_EXPRESSION) {
            at = parent;
            parent = self.syntactic_parent(at)?;
        }
        Some((at, parent))
    }

    fn unchecked_map_observation(&self, at: NodeId, access: NodeId, value: &HirType) -> bool {
        let Some(member) = self.member_reference(access) else {
            return false;
        };
        if member.receiver != at || member.indexed || member.optional {
            return false;
        }
        let Some(name) = self.literal_name(member.key) else {
            return false;
        };
        if name == "size" {
            return true;
        }
        let Some((callee, call)) = self.unchecked_map_use(access) else {
            return false;
        };
        if !self
            .invocation(call)
            .is_some_and(|site| site.callee == callee && !site.construct && !site.optional)
        {
            return false;
        }
        match name.as_str() {
            "set" => self.unchecked_map_use(call).is_some_and(|(_, parent)| {
                self.kind_of(parent) == Some(syntax::EXPRESSION_STATEMENT)
            }),
            "get" if *value == HirType::Erased => {
                self.unchecked_map_use(call)
                    .is_some_and(|(argument, parent)| {
                        self.invocation(parent).is_some_and(|site| {
                            site.arguments(self)
                                .iter()
                                .position(|&arg| arg == argument)
                                .is_some_and(|at| {
                                    self.parameter_representation(parent, at)
                                        == Some(HirType::Erased)
                                })
                        })
                    })
            }
            "clear" | "has" | "delete" | "get" => true,
            _ => false,
        }
    }

    /// `Object.fromEntries(entries)`: the record `o[k] = v` for each pair makes.
    pub(super) fn lower_from_entries(
        &mut self,
        id: NodeId,
        entries: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self
            .type_of(id)
            .filter(property_keys::string_record_type)
            .ok_or_else(|| {
                self.unsupported(
                    id,
                    "an `Object.fromEntries` whose values have no type, so nothing says what \
                     record it makes",
                )
            })?;
        let origin = self.origin(id);
        let kind = self.push(
            OpKind::ConstFloat(f64::from(crate::hir::tables::STRING)),
            HirType::NUMBER,
            origin.clone(),
        );
        let table = self.push(
            OpKind::Call {
                callee: Callee::External("nts_table_new".to_owned()),
                args: vec![kind],
                frame: None,
            },
            ty.clone(),
            origin.clone(),
        );
        let filling = Filling {
            at: id,
            table,
            ty: &ty,
        };
        self.fill_table_from(entries, filling, &origin)?;
        Ok(table)
    }

    /// The contents, by the first of the three ways in the module's list that
    /// reads them.
    fn fill_table_from(
        &mut self,
        contents: NodeId,
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        if filling.takes_pairs()
            && let Some(pairs) = self.written_pairs(contents)
        {
            // A record's key is converted as it is inserted, which may run code
            // and comes after every pair was evaluated.
            let converts = filling.is_a_record()
                && !pairs.iter().all(|[key, _]| {
                    self.type_of(*key) == Some(HirType::Managed(ManagedType::String))
                });
            return if pairs.len() <= INSERTED_IN_PLACE && !converts {
                self.insert_pairs(&pairs, filling, origin)
            } else {
                self.insert_columns(&pairs, filling, origin)
            };
        }
        let (sequence, forced) = self.sequence_source(contents);
        let source = if filling.takes_pairs() || forced.is_some() {
            self.lower_expression(sequence)?
        } else {
            // **At the array the contents are going to be walked as.** `new
            // Set<number>([])` types its literal `never[]` and falls back to
            // the *contextual* type, which is the constructor's `Iterable<T>`
            // -- not an array, so the literal refused for a shape it was about
            // to be given.
            let [member, _] = filling.halves();
            let wanted = HirType::Managed(ManagedType::Array(Box::new(member.clone())));
            self.lower_expecting(sequence, &wanted)?
        };
        match self.values[source.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Array(element)) if forced.is_none() => {
                self.insert_elements(contents, (source, *element), filling, origin)
            }
            _ => self.insert_a_walk((sequence, source), forced, filling, origin),
        }
    }

    /// The pairs of `[[k, v], ...]`, where every element is written as two
    /// plain expressions. `None` for a spread, a hole or an element that is a
    /// pair by its type only, which have to be read as values.
    fn written_pairs(&self, contents: NodeId) -> Option<Vec<[NodeId; 2]>> {
        let elements = |node: NodeId| {
            let node = self.through_assertions(node);
            (self.kind_of(node) == Some(syntax::ARRAY_LITERAL_EXPRESSION))
                .then(|| self.children(node))
        };
        elements(contents)?
            .into_iter()
            .map(|pair| {
                let halves: [NodeId; 2] = elements(pair)?.try_into().ok()?;
                halves
                    .iter()
                    .all(|&half| {
                        !matches!(
                            self.kind_of(half),
                            Some(syntax::SPREAD_ELEMENT | syntax::OMITTED_EXPRESSION)
                        )
                    })
                    .then_some(halves)
            })
            .collect()
    }

    /// `m.set(k, v)` for each written pair, in order.
    fn insert_pairs(
        &mut self,
        pairs: &[[NodeId; 2]],
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let types = filling.halves();
        for pair in pairs {
            let mut halves = Vec::with_capacity(2);
            for (&node, ty) in pair.iter().zip(types) {
                let value = self.lower_expecting(node, ty)?;
                halves.push(self.erased_into(value, ty, node, origin)?);
            }
            self.insert(filling, halves, origin)?;
        }
        Ok(())
    }

    /// A long literal: its keys in one array and its values in another, then
    /// one loop that inserts them.
    fn insert_columns(
        &mut self,
        pairs: &[[NodeId; 2]],
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let types = filling.halves();
        let mut written: [Vec<(ValueId, NodeId)>; 2] = [Vec::new(), Vec::new()];
        for pair in pairs {
            for ((half, &node), ty) in written.iter_mut().zip(pair).zip(types) {
                half.push((self.lower_expecting(node, ty)?, node));
            }
        }
        let mut columns = Vec::with_capacity(2);
        for (half, ty) in written.into_iter().zip(types) {
            let column = self.column_of(&half, ty, origin)?;
            let element = column.element.clone();
            columns.push((self.array_of_column(column, origin), element));
        }
        #[allow(clippy::cast_precision_loss)]
        let count = pairs.len() as f64;
        let length = self.push(OpKind::ConstFloat(count), HirType::NUMBER, origin.clone());
        self.each_index(length, origin, |lower, index| {
            let halves = columns
                .iter()
                .map(|(array, element)| {
                    let value = lower.push(
                        OpKind::ArrayGet {
                            array: *array,
                            index,
                            checked: true,
                        },
                        element.clone(),
                        origin.clone(),
                    );
                    lower.erased(value, Absent::Impossible, origin)
                })
                .collect();
            lower.insert(filling, halves, origin)
        })
    }

    /// One half of every pair as a column: of the values' own type where they
    /// share one that an array holds and none can be absent, which keeps what
    /// the table is proved to hold, and erased otherwise.
    fn column_of(
        &mut self,
        half: &[(ValueId, NodeId)],
        want: &HirType,
        origin: &Origin,
    ) -> Result<Column, Diagnostic> {
        let first = self.values[half[0].0.0 as usize].ty.clone();
        let shared = matches!(first, HirType::Managed(_) | HirType::Float { bits: 64 })
            && half.iter().all(|&(value, node)| {
                self.values[value.0 as usize].ty == first
                    && self.absence_at_excluding(node, &first, false) == Absent::Impossible
            });
        let mut values = Vec::with_capacity(half.len());
        for &(value, node) in half {
            let erased = self.erased_into(value, want, node, origin)?;
            values.push(if shared { value } else { erased });
        }
        Ok(Column {
            element: if shared { first } else { HirType::Erased },
            values,
        })
    }

    fn array_of_column(&mut self, column: Column, origin: &Origin) -> ValueId {
        #[allow(clippy::cast_precision_loss)]
        let count = column.values.len() as f64;
        let length = self.push(OpKind::ConstFloat(count), HirType::NUMBER, origin.clone());
        let array = self.push(
            OpKind::ArrayNew {
                length,
                // Filled: every element is a value already, stored below with nothing in between.
                fill: ArrayFill::Filled,
                region: None,
            },
            HirType::Managed(ManagedType::Array(Box::new(column.element))),
            origin.clone(),
        );
        for (at, value) in column.values.into_iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let at = at as f64;
            let index = self.push(OpKind::ConstFloat(at), HirType::NUMBER, origin.clone());
            self.push(
                OpKind::ArraySet {
                    array,
                    index,
                    value,
                    checked: true,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        array
    }

    /// An array's elements: a `Set`'s members, or a `Map`'s pairs taken apart.
    fn insert_elements(
        &mut self,
        contents: NodeId,
        (source, element): (ValueId, HirType),
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let pair = filling
            .takes_pairs()
            .then(|| self.pair_shape(contents, &element))
            .transpose()?;
        let written = self.written_halves(contents, filling.takes_pairs());
        if self.in_unchecked_javascript(contents) {
            for (schema, want) in written.into_iter().zip(filling.halves()) {
                self.check_unchecked_javascript_source_type(contents, schema, want)?;
            }
        }
        let length = self.push(OpKind::Length(source), HirType::NUMBER, origin.clone());
        self.each_index(length, origin, |lower, index| {
            // Checked, not because it can fail but because `bounds.rs` is where
            // that is decided: `i < nts_length(xs)` is the relation its interval
            // domain is built to eliminate.
            let entry = lower.push(
                OpKind::ArrayGet {
                    array: source,
                    index,
                    checked: true,
                },
                element,
                origin.clone(),
            );
            let halves = lower.insertion_arguments(entry, pair.as_ref(), written, origin);
            lower.insert(filling, halves, origin)
        })
    }

    /// `body` for each index below `length`.
    pub(super) fn each_index<E>(
        &mut self,
        length: ValueId,
        origin: &Origin,
        body: impl FnOnce(&mut Self, ValueId) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let header = self.new_block();
        let inside = self.new_block();
        let exit = self.new_block();
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![start],
        });

        self.switch_to(header);
        let index = self.push_block_param(header, HirType::NUMBER, origin.clone());
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: index,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: more,
            then_target: inside,
            then_args: Vec::new(),
            else_target: exit,
            else_args: Vec::new(),
        });

        self.switch_to(inside);
        body(self, index)?;
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let next = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: index,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![next],
        });
        self.switch_to(exit);
        Ok(())
    }

    /// Everything else a `for...of` walks, inserted a step at a time.
    ///
    /// A table's walk reads its entries as its view's types, which is a claim
    /// (`hir::claims`): the entry a wider alias put there is inserted as what
    /// it is, under a key that is asked what it is. A record's key is read as
    /// what it is, since its conversion asks.
    fn insert_a_walk(
        &mut self,
        (sequence, source): (NodeId, ValueId),
        forced: Option<&'static str>,
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        if forced.is_none() {
            self.holds_only_its_own(sequence, source, "a copy")?;
        }
        let binds = Self::pair_walk(&self.values[source.0 as usize].ty, forced).map_or(1, |_| 2);
        let mut walk = self.walk_of(sequence, source, forced, binds)?;
        if let Walk::Entries { key, .. } = &mut walk
            && filling.is_a_record()
        {
            *key = HirType::Erased;
        }
        let (source, cursor, lent) = self.walk_start(&walk, source, origin)?;
        let carried: Vec<u32> = cursor.into_iter().collect();
        let steps = !matches!(walk, Walk::Protocol { .. } | Walk::Generator { .. });
        let record = self.begin_loop(filling.at, &carried, steps, origin)?;
        let (stepped, at) = if let Some(cursor) = cursor {
            (None, self.bindings[&cursor])
        } else {
            let (step, done) = self.protocol_step(filling.at, &walk, origin)?;
            (Some(step), done)
        };
        let more = self.walk_condition(&walk, at, source, origin)?;
        self.test_loop(more, &record);

        self.switch_to(record.body);
        let halves = self.walked_halves(sequence, &walk, (source, at, stepped), filling, origin)?;
        self.insert(filling, halves, origin)?;
        let step = cursor.map_or(Step::None, |cursor| Step::Walk {
            cursor,
            walk,
            sequence: source,
        });
        self.end_loop(&record, step)?;
        self.unlend_walked(lent, origin);
        Ok(())
    }

    /// What one step of a walk inserts: a `Map`'s pair as its two reads or
    /// taken apart, and a `Set`'s member, which is a pair where the walk's
    /// element is one.
    fn walked_halves(
        &mut self,
        sequence: NodeId,
        walk: &Walk,
        (source, at, stepped): (ValueId, ValueId, Option<ValueId>),
        filling: Filling<'_>,
        origin: &Origin,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        // An element has no node of its own, so what a null pointer of it means
        // is what the table's own type arguments say.
        let written = self.table_arguments(filling);
        if !walks_pairs(walk) {
            let turn = (source, at, stepped);
            if !filling.takes_pairs() {
                // A member the source says nothing of is what the table's own
                // type says it may be.
                let held = Some(&HirType::Erased);
                let member = self.walk_element_into(walk, Some(sequence), turn, held, origin)?;
                return Ok(self.insertion_arguments(member, None, written, origin));
            }
            let element = self.walk_element(walk, source, at, stepped, origin)?;
            let ty = self.values[element.0 as usize].ty.clone();
            let pair = Some(self.pair_shape(sequence, &ty)?);
            return Ok(self.insertion_arguments(element, pair.as_ref(), written, origin));
        }
        let read = self.read_element(walk, source, at, origin)?;
        if filling.takes_pairs() {
            self.stop_a_widened_value(filling, &read, written[1]);
            return Ok(read
                .into_iter()
                .zip(written)
                .map(|(value, half)| self.erased_at(value, half, origin))
                .collect());
        }
        let pair: [ValueId; 2] = read
            .try_into()
            .map_err(|_| self.unsupported(sequence, "a pair walk that read other than two"))?;
        let [member, _] = filling.halves();
        let built = self.pair_of(sequence, member, pair, Some(sequence))?;
        Ok(vec![self.erased(built, Absent::Impossible, origin)])
    }

    /// Copying a `Map` whose value a wider alias wrote, which its view's type
    /// does not say. The tag test is the contents proof's to answer, and is
    /// gone where it proves the source's values.
    fn stop_a_widened_value(
        &mut self,
        filling: Filling<'_>,
        halves: &[ValueId],
        written: Option<TypeId>,
    ) {
        let Some(&value) = halves.last() else {
            return;
        };
        let op = &self.values[value.0 as usize];
        if let OpKind::Unerase { value: read, .. } = op.kind {
            let want = op.ty.clone();
            super::claimed_reads::stop_a_lie(self, filling.at, read, written, &want);
        }
    }

    /// The one insertion, of a key and a value or of a member.
    fn insert(
        &mut self,
        filling: Filling<'_>,
        halves: Vec<ValueId>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        if let (true, &[key, value]) = (filling.is_a_record(), halves.as_slice()) {
            let set = property_keys::Action::Set(value);
            return property_keys::apply(self, filling.at, filling.table, key, set).map(|_| ());
        }
        let helper = if filling.takes_pairs() {
            "nts_map_set"
        } else {
            "nts_set_add"
        };
        for (&half, want) in halves.iter().zip(filling.halves()) {
            self.check_unchecked_javascript_transfer(filling.at, half, want)?;
        }
        let mut args = vec![filling.table];
        args.extend(halves);
        self.keyed_call(helper, filling.ty, args, HirType::Void, origin.clone());
        Ok(())
    }

    /// The checker types a table's two halves were written at: the type
    /// arguments of a `new Map` or `new Set`, and a record's value.
    fn table_arguments(&self, filling: Filling<'_>) -> [Option<TypeId>; 2] {
        let Some(ty) = self.snapshot.node_types.get(&filling.at) else {
            return [None, None];
        };
        if filling.is_a_record() {
            let signatures = self.snapshot.index_signatures.get(ty);
            return [
                None,
                signatures.and_then(|all| all.first()).map(|one| one.value),
            ];
        }
        let arguments = self.snapshot.type_arguments.get(ty);
        [0, 1].map(|at| arguments.and_then(|arguments| arguments.get(at)).copied())
    }

    /// What the program's types say the keys and the values of `table` are.
    ///
    /// A key that may be absent is held erased, so that `null` and `undefined`
    /// stay two keys (`table_key_within`), and this is the representation it
    /// has everywhere else. A `Set`'s two halves are both its members.
    pub(super) fn table_payloads(&self, table: NodeId) -> [Option<HirType>; 2] {
        let of = |at| self.represent(self.table_argument(table, at)?);
        match self.type_of(table) {
            Some(HirType::Managed(ManagedType::Set(_))) => [of(0), of(0)],
            Some(HirType::Managed(ManagedType::Map(..))) => [of(0), of(1)],
            _ => [None, None],
        }
    }

    fn table_argument(&self, table: NodeId, at: usize) -> Option<TypeId> {
        let ty = self.stated(*self.snapshot.node_types.get(&table)?);
        self.snapshot.type_arguments.get(&ty)?.get(at).copied()
    }

    /// A Map's tagged value can be projected to a nullable pointer when
    /// its declared value type permits that pointer's absence.
    pub(super) fn map_value_absence(&self, table: NodeId, payload: &HirType) -> Absent {
        self.table_argument(table, 1)
            .map_or(Absent::Impossible, |ty| {
                self.absence_of_type(ty, payload, false)
            })
    }

    /// `value`, read out of a table that the program says holds `payload`s, for
    /// a slot of type `want`.
    ///
    /// The tag has done its work once the entry is read: an array of `string |
    /// undefined` holds a null pointer, and its own type says which absence
    /// that is.
    pub(super) fn out_of_a_table(
        &mut self,
        value: ValueId,
        payload: Option<&HirType>,
        want: &HirType,
        id: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if self.values[value.0 as usize].ty == HirType::Erased
            && payload == Some(want)
            && crate::hir::tags::payload_is_a_reference(want)
        {
            self.materialize(id, want)?;
            let origin = self.origin(id);
            return Ok(self.push(OpKind::unerase(value), want.clone(), origin));
        }
        self.coerce(value, want, id)
    }

    /// `value` erased, with the absence the type it is written at allows.
    fn erased_at(&mut self, value: ValueId, written: Option<TypeId>, origin: &Origin) -> ValueId {
        let have = self.values[value.0 as usize].ty.clone();
        let absent = written.map_or(Absent::Impossible, |ty| {
            self.absence_of_type(ty, &have, false)
        });
        self.erased(value, absent, origin)
    }

    /// How a map's `[key, value]` element stores its two halves.
    ///
    /// **Asking only about the first was a real hole.** A tuple whose members
    /// differ is an object layout with two fields; a tuple whose members agree
    /// -- `Map<number, number>` -- is an *array*, because two slots of one
    /// representation are storage that needs no names. Both are `[K, V]` to the
    /// checker, and `mapOfNumbers` in the fixture is the arm that found it: it
    /// refused beside three string-keyed arms that passed.
    ///
    /// Arity is the checker's. `Map<K, V>`'s constructor takes
    /// `readonly (readonly [K, V])[]`, so an array of three would not have
    /// typechecked; the slot reads are still emitted checked, because
    /// `bounds.rs` is where an index proof is spent or kept.
    fn pair_shape(&mut self, contents: NodeId, element: &HirType) -> Result<Pair, Diagnostic> {
        match element {
            HirType::Managed(ManagedType::Object(pair)) => {
                let layout = self.layout_of(contents, *pair)?;
                if layout.fields.len() != 2 {
                    return Err(self.unsupported(
                        contents,
                        "a `new Map` over an array of tuples that are not exactly two long",
                    ));
                }
                Ok(Pair::Fields(layout))
            }
            HirType::Managed(ManagedType::Array(slot)) => Ok(Pair::Slots((**slot).clone())),
            _ => Err(self.unsupported(
                contents,
                "a `new Map` over an array whose elements are not `[key, value]` pairs",
            )),
        }
    }

    /// What an insertion takes of one element: the element itself for a `Set`,
    /// and for a `Map` the pair's two halves, read the way its representation
    /// stores them. Everything crosses erased, because that is what a table
    /// holds, with the absence the type it is written at allows (`written`): an
    /// element has no node of its own.
    fn insertion_arguments(
        &mut self,
        entry: ValueId,
        pair: Option<&Pair>,
        written: [Option<TypeId>; 2],
        origin: &Origin,
    ) -> Vec<ValueId> {
        let Some(pair) = pair else {
            return vec![self.erased_at(entry, written[0], origin)];
        };
        let mut halves = Vec::with_capacity(2);
        for (half, written) in (0..2u32).zip(written) {
            let (kind, ty) = match pair {
                Pair::Fields(layout) => (
                    OpKind::FieldGet {
                        object: entry,
                        field: half,
                    },
                    layout.fields[half as usize].ty.clone(),
                ),
                Pair::Slots(slot) => {
                    let index = self.push(
                        OpKind::ConstFloat(f64::from(half)),
                        HirType::NUMBER,
                        origin.clone(),
                    );
                    (
                        OpKind::ArrayGet {
                            array: entry,
                            index,
                            checked: true,
                        },
                        slot.clone(),
                    )
                }
            };
            let value = self.push(kind, ty, origin.clone());
            halves.push(self.erased_at(value, written, origin));
        }
        halves
    }

    /// The checker types `new Set(xs)`'s elements, or `new Map(entries)`'s two
    /// halves, are written at -- what [`Self::absence_of_type`] asks of a value
    /// an array hands out. `None` where the contents' type says nothing that
    /// specific, which erases as a value with no absence, as before.
    fn written_halves(&self, contents: NodeId, is_a_map: bool) -> [Option<TypeId>; 2] {
        let kind = |ty: TypeId| {
            self.snapshot
                .types
                .get(ty.0 as usize)
                .map(|record| &record.kind)
        };
        let element =
            self.snapshot
                .node_types
                .get(&contents)
                .and_then(|ty| match kind(self.stated(*ty)) {
                    Some(TypeKind::Array(element)) => Some(self.stated(*element)),
                    _ => None,
                });
        if !is_a_map {
            return [element, None];
        }
        match element.and_then(kind) {
            Some(TypeKind::Tuple(tuple)) if tuple.elements.len() == 2 => {
                [Some(tuple.elements[0]), Some(tuple.elements[1])]
            }
            _ => [None, None],
        }
    }
}
