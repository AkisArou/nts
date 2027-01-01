use crate::hir::{Program, tables};

use super::{
    Absent, BinOp, Callee, Diagnostic, Format, Frame, FuncBuilder, HirType, ManagedType, OpKind,
    Registry, TEXT, TypeId, ValueId, tags,
};

const TABLE_NEW_NULL_PROTO: &str = "nts_table_new_null_proto";
const TABLE_HAS_NULL_PROTO: &str = "nts_table_has_null_proto";

impl FuncBuilder<'_> {
    pub(in crate::hir::lower) fn inspected_table_constructor(&self) -> &'static str {
        if self.inspect_entry("inspectDictionaryEnter").is_some() {
            TABLE_NEW_NULL_PROTO
        } else {
            "nts_table_new"
        }
    }

    pub(super) fn inspect_table_entry_type(&self, source: Option<TypeId>) -> Option<TypeId> {
        let signatures = self.snapshot.index_signatures.get(&source?)?;
        signatures.iter().find_map(|signature| {
            (self.represent(signature.key).as_ref() == Some(&TEXT)).then_some(signature.value)
        })
    }

    pub(super) fn inspect_dictionary(
        &mut self,
        frame: Frame,
        table: ValueId,
        entry: &HirType,
        source: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let length = self.push(OpKind::Length(table), HirType::NUMBER, origin.clone());
        let zero = self.inspect_number(0.0, site);
        let empty = self.inspect_bin(site, BinOp::Eq, length, zero, HirType::Bool);
        let null_proto =
            self.call_runtime(TABLE_HAS_NULL_PROTO, vec![table], HirType::Bool, &origin);
        let identity =
            self.inspect_enter(frame, table, empty, Format::Dictionary { null_proto })?;
        let keys = self.call_runtime(
            "nts_map_keys_str",
            vec![table],
            HirType::Managed(ManagedType::Array(Box::new(TEXT))),
            &origin,
        );
        let output = self.inspect_output(site);
        let children = self.inspect_deeper(frame);
        self.inspect_dictionary_entries(children, (table, keys, length), (entry, source), output)?;
        self.inspect_call(
            site,
            "inspectDictionaryLeave",
            vec![frame.state, identity, frame.depth, output, null_proto],
        )
    }

    fn inspect_dictionary_entries(
        &mut self,
        frame: Frame,
        (table, keys, length): (ValueId, ValueId, ValueId),
        (entry, source): (&HirType, Option<TypeId>),
        output: ValueId,
    ) -> Result<(), Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let kind = self.push(
            OpKind::ConstInt(i128::from(tables::STRING)),
            HirType::Int {
                bits: 32,
                signed: false,
            },
            origin.clone(),
        );
        let zero = self.inspect_number(0.0, site);
        let one = self.inspect_number(1.0, site);
        let (head, body, end) = (self.new_block(), self.new_block(), self.new_block());
        let index = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.inspect_jump(head, vec![zero]);
        self.switch_to(head);
        let more = self.inspect_bin(site, BinOp::Lt, index, length, HirType::Bool);
        self.inspect_branch(more, body, end);
        self.switch_to(body);
        let key = self.push(
            OpKind::ArrayGet {
                array: keys,
                index,
                checked: true,
            },
            TEXT,
            origin.clone(),
        );
        let erased_key = self.erased(key, Absent::Impossible, &origin);
        let value = self.call_runtime(
            "nts_map_get",
            vec![table, erased_key, kind],
            HirType::Erased,
            &origin,
        );
        let absence = source.map_or(Absent::Impossible, |ty| {
            self.absence_of_type(ty, entry, false)
        });
        let value = if *entry == HirType::Erased {
            value
        } else if crate::hir::claims::claimed_tag(entry).is_some() {
            self.push(
                OpKind::claimed_unerase_or_absent(value, absence),
                entry.clone(),
                origin,
            )
        } else {
            self.push(OpKind::unerase(value), entry.clone(), origin)
        };
        let absent = if tags::payload_is_a_reference(entry) {
            absence
        } else {
            Absent::Impossible
        };
        let rendered = self.inspect_child(frame, value, source, absent)?;
        let property = self.inspect_call(site, "inspectProperty", vec![key, rendered])?;
        self.inspect_append(site, output, property);
        let next = self.inspect_bin(site, BinOp::Add, index, one, HirType::NUMBER);
        self.inspect_jump(head, vec![next]);
        self.switch_to(end);
        Ok(())
    }
}

/// Keep the prototype distinction only when an inspection can read a dictionary.
pub(super) fn discard_unobserved_prototypes(program: &mut Program, inspections: &Registry) {
    if inspections
        .0
        .borrow()
        .iter()
        .any(|walk| matches!(walk.shape.held, HirType::Managed(ManagedType::Table(..))))
    {
        return;
    }
    for op in program
        .funcs
        .iter_mut()
        .flat_map(|function| &mut function.values)
    {
        if let OpKind::Call {
            callee: Callee::External(name),
            ..
        } = &mut op.kind
            && name == TABLE_NEW_NULL_PROTO
        {
            name.clear();
            name.push_str("nts_table_new");
        }
    }
}
