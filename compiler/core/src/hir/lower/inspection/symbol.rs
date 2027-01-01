use super::super::{Layout, NodeId, PropertyKey, interfaces, own_keys::OwnKeys, syntax};
use super::{Absent, Diagnostic, Enumerated, Frame, FuncBuilder, OpKind, TEXT, TypeId, ValueId};
use nts_semantic_schema::{JsText, WellKnownSymbol, walk};

pub(super) struct SymbolEntry {
    key: PropertyKey,
    from: Enumerated,
    spelling: JsText,
}

impl FuncBuilder<'_> {
    pub(super) fn inspect_symbols(
        &self,
        site: NodeId,
        owner: TypeId,
        layout: &Layout,
    ) -> Result<Vec<SymbolEntry>, Diagnostic> {
        self.enumerable_members(owner, layout, |key| matches!(key, PropertyKey::Symbol(_)))
            .into_iter()
            .map(|(from, key)| {
                let PropertyKey::Symbol(symbol) = *key else {
                    unreachable!()
                };
                if interfaces::property(self.snapshot, owner, key)
                    .is_some_and(|property| property.optional)
                {
                    return Err(self.unsupported(
                        site,
                        "a symbol key with an unsettled own-key position in console inspection",
                    ));
                }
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
                WellKnownSymbol::ToStringTag => return None,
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

    pub(super) fn inspect_symbol_entries(
        &mut self,
        children: Frame,
        object: ValueId,
        output: ValueId,
        own: &OwnKeys,
        symbols: Vec<SymbolEntry>,
    ) -> Result<(), Diagnostic> {
        let site = children.site;
        let origin = self.origin(site);
        for entry in symbols {
            let value = match entry.from {
                Enumerated::Slot(slot) => {
                    let ty = own.layout.fields[slot].ty.clone();
                    let source = self.inspect_property_source(own.owner, &entry.key);
                    let absent = source.map_or(Absent::Impossible, |ty_id| {
                        self.absence_of_type(ty_id, &ty, false)
                    });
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
        }
        Ok(())
    }
}
