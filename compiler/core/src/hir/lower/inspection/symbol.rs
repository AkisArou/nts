use super::super::{Declares, Layout, NodeId, PropertyKey, own_keys::OwnKeys, syntax};
use super::{
    Absent, Diagnostic, Enumerated, Frame, FuncBuilder, OpKind, Origin, TEXT, TypeId, ValueId, tags,
};
use nts_semantic_schema::{JsText, WellKnownSymbol, walk};

pub(super) struct SymbolEntry {
    key: PropertyKey,
    from: Enumerated,
    spelling: JsText,
    bit: Option<u32>,
}

impl FuncBuilder<'_> {
    pub(super) fn inspect_symbols(
        &self,
        site: NodeId,
        owner: TypeId,
        layout: &Layout,
    ) -> Result<Vec<SymbolEntry>, Diagnostic> {
        let keys =
            self.enumerable_members(owner, layout, |key| matches!(key, PropertyKey::Symbol(_)));
        let only_symbol = keys.len() == 1;
        keys.into_iter()
            .map(|(from, key)| {
                let PropertyKey::Symbol(symbol) = *key else {
                    unreachable!()
                };
                let bit = if self.declares(owner, key) == Declares::Optionally {
                    if !only_symbol {
                        return Err(self.unsupported(
                            site,
                            "a symbol key with an unsettled own-key position in console inspection",
                        ));
                    }
                    Some(self.enumerated_bit(site, owner, key)?)
                } else {
                    None
                };
                let description = self.inspected_symbol_description(symbol).ok_or_else(|| {
                    self.unsupported(
                        site,
                        "a symbol key without a fixed description in console inspection",
                    )
                })?;
                let spelling = JsText::from("Symbol(")
                    .concat(&description)
                    .concat(&")".into());
                Ok(SymbolEntry {
                    key: key.clone(),
                    from,
                    spelling,
                    bit,
                })
            })
            .collect()
    }

    fn inspected_symbol_description(&self, symbol: TypeId) -> Option<JsText> {
        if let Some((&known, _)) = self
            .snapshot
            .well_known_symbols
            .iter()
            .find(|&(_, &ty)| ty == symbol)
        {
            let member = match known {
                WellKnownSymbol::AsyncIterator => "asyncIterator",
                WellKnownSymbol::HasInstance => "hasInstance",
                WellKnownSymbol::IsConcatSpreadable => "isConcatSpreadable",
                WellKnownSymbol::Iterator => "iterator",
                WellKnownSymbol::Match => "match",
                WellKnownSymbol::MatchAll => "matchAll",
                WellKnownSymbol::Replace => "replace",
                WellKnownSymbol::Search => "search",
                WellKnownSymbol::Species => "species",
                WellKnownSymbol::Split => "split",
                WellKnownSymbol::ToPrimitive => "toPrimitive",
                WellKnownSymbol::Unscopables => "unscopables",
                WellKnownSymbol::Dispose => "dispose",
                WellKnownSymbol::AsyncDispose => "asyncDispose",
                WellKnownSymbol::ToStringTag => "toStringTag",
            };
            return Some(format!("Symbol.{member}").into());
        }
        let binding = self.snapshot.types.get(symbol.0 as usize)?.symbol?;
        let declarations = &self.snapshot.symbols.get(binding.0 as usize)?.declarations;
        let &[declaration] = declarations.as_slice() else {
            return None;
        };
        let initializer = walk::child(self.snapshot, declaration, "initializer")?;
        let initializer = walk::through_value_wrappers(self.snapshot, initializer)?;
        let call = self.call_site(initializer)?;
        let direct = self
            .builtin_global_reference(call.callee)
            .is_some_and(|global| global.name == "Symbol");
        let registry = self
            .builtin_global_member(call.callee)
            .is_some_and(|(global, name)| global.name == "Symbol" && name == "for");
        if call.construct || call.optional || (!direct && !registry) {
            return None;
        }
        let arguments = call.arguments(self);
        match arguments.first() {
            None if direct => Some(JsText::default()),
            Some(&argument) => {
                let argument = walk::through_value_wrappers(self.snapshot, argument)?;
                match self.kind_of(argument)? {
                    syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL => {
                        self.node(argument).text.clone()
                    }
                    _ => None,
                }
            }
            None => None,
        }
    }

    pub(super) fn inspect_symbol_presence(
        &mut self,
        object: ValueId,
        symbols: &[SymbolEntry],
        origin: &Origin,
    ) -> Vec<Option<ValueId>> {
        symbols
            .iter()
            .map(|symbol| symbol.bit.map(|bit| self.has_bit(object, bit, origin)))
            .collect()
    }

    pub(super) fn inspect_symbol_entries(
        &mut self,
        children: Frame,
        object: ValueId,
        output: ValueId,
        own: &OwnKeys,
        symbols: Vec<SymbolEntry>,
        presence: Vec<Option<ValueId>>,
    ) -> Result<(), Diagnostic> {
        let site = children.site;
        let origin = self.origin(site);
        for (entry, present) in symbols.into_iter().zip(presence) {
            let include = present.map(|test| {
                let (yes, join) = (self.new_block(), self.new_block());
                self.inspect_branch(test, yes, join);
                self.switch_to(yes);
                join
            });
            let value = match entry.from {
                Enumerated::Slot(slot) => {
                    let ty = own.layout.fields[slot].ty.clone();
                    let source = self.inspect_property_source(own.owner, &entry.key);
                    let mut absent = source.map_or(Absent::Impossible, |ty_id| {
                        self.absence_of_type(ty_id, &ty, false)
                    });
                    if absent == Absent::Impossible
                        && entry.bit.is_some()
                        && tags::payload_is_a_reference(&ty)
                    {
                        absent = Absent::Undefined;
                    }
                    let value = self.push(
                        OpKind::FieldGet {
                            object,
                            field: u32::try_from(slot).unwrap_or(u32::MAX),
                        },
                        ty,
                        origin.clone(),
                    );
                    self.inspect_child(children, value, source, absent)?
                }
                Enumerated::Getter => {
                    self.inspect_accessor_label(children, own.owner, &entry.key)?
                }
                Enumerated::Method => {
                    return Err(self.unsupported(site, "a symbol method in console inspection"));
                }
            };
            let name = self.push(OpKind::ConstString(entry.spelling), TEXT, origin.clone());
            let text = self.inspect_call(site, "inspectSymbolProperty", vec![name, value])?;
            self.inspect_append(site, output, text);
            if let Some(join) = include {
                self.inspect_jump(join, vec![]);
                self.switch_to(join);
            }
        }
        Ok(())
    }
}
