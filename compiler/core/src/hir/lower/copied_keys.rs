//! Whether the copy an object literal makes by a spread has the keys, in the
//! order, that JavaScript's has.
//!
//! `{ ...source }` copies the fields of `source`'s layout. JavaScript copies its
//! own enumerable properties, which are not always those: an error's `message`
//! is not enumerable, and an object may have more properties than the type it is
//! held at names. And the copy's keys are in the order its members wrote them,
//! where its layout has the order the checker gave its type. A copy that differs
//! keeps its fields and can be read; listing its keys is refused
//! ([`FuncBuilder::copies_list_their_keys`]).

use super::{
    Declares, FuncBuilder, HirType, Layout, ManagedType, NodeId, PropertyKey, TypeId,
    error_keys::{an_error_has, made_by_new},
    object_builtins::property_order,
    syntax,
};

/// What lists the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lister {
    /// An `Object` static, `for...in`, or inspection of an object's fields.
    Keys,
    /// An `Object` static of whose array only the `length` is read, which no
    /// order changes.
    Count,
    /// `JSON.stringify`.
    Json,
}

/// Every allocation that takes another object's own keys.
pub(super) fn copies(probe: &FuncBuilder) -> Vec<NodeId> {
    (0..probe.snapshot.nodes.len())
        .filter_map(|at| u32::try_from(at).ok().map(NodeId))
        .filter(|&id| match probe.kind_of(id) {
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => {
                probe.children(id).into_iter().any(|member| {
                    probe.kind_of(member) == Some(syntax::SPREAD_ASSIGNMENT)
                        && probe.object_rest_target(member).is_none()
                })
            }
            Some(syntax::BINDING_ELEMENT | syntax::SPREAD_ASSIGNMENT) => {
                probe.object_rest_target(id).is_some()
            }
            _ => false,
        })
        .collect()
}

impl FuncBuilder<'_> {
    /// What the call or the loop `id` lists the keys for.
    pub(super) fn lister_at(&self, id: NodeId) -> Lister {
        let mut listed = id;
        while let Some(around) = self.syntactic_parent(listed) {
            match self.kind_of(around) {
                Some(syntax::PARENTHESIZED_EXPRESSION) => listed = around,
                Some(syntax::PROPERTY_ACCESS_EXPRESSION)
                    if self.children(around).last().is_some_and(|name| {
                        *name != listed && self.literal_name(*name).as_deref() == Some("length")
                    }) =>
                {
                    return Lister::Count;
                }
                _ => break,
            }
        }
        Lister::Keys
    }

    /// Whether every copy the program makes as `owner`, laid out as `layout`,
    /// has the keys `lister` would read from the layout, in its order; the
    /// reason where one does not.
    pub(super) fn copies_list_their_keys(
        &mut self,
        id: NodeId,
        owner: TypeId,
        layout: &Layout,
        lister: Lister,
    ) -> Result<(), String> {
        self.copied_keys(id, owner, layout, lister, &mut Vec::new())
    }

    fn copied_keys(
        &mut self,
        id: NodeId,
        owner: TypeId,
        layout: &Layout,
        lister: Lister,
        seen: &mut Vec<TypeId>,
    ) -> Result<(), String> {
        if seen.contains(&owner) {
            return Ok(());
        }
        seen.push(owner);
        let layout_keys = self.keys_of_the_layout(owner, layout);
        let optional = lister != Lister::Json
            && layout_keys.iter().any(|name| {
                self.declares(owner, &PropertyKey::Name(name.clone())) == Declares::Optionally
            });
        let added = self.added_keys.clone();
        let mut copies = added.copies.laid_out_as(self, owner, layout);
        if optional {
            copies.extend(added.copies.named_alike(self, &layout_keys));
            copies.sort_unstable();
            copies.dedup();
        }
        for literal in copies {
            if let Some(rest) = self.object_rest_site(literal) {
                self.keys_of_rest(id, rest, &layout_keys, lister, seen)?;
            } else if self.json_spread_members(literal, layout).is_none() {
                self.copy_of(id, literal, &layout_keys, (lister, optional), seen)?;
            }
        }
        Ok(())
    }

    fn keys_of_rest(
        &mut self,
        id: NodeId,
        rest: super::object_rest::RestSite,
        layout_keys: &[String],
        lister: Lister,
        seen: &mut Vec<TypeId>,
    ) -> Result<(), String> {
        let Some(excluded) = rest.excluded else {
            return Err("an object rest with a computed exclusion".to_owned());
        };
        let Some(HirType::Managed(ManagedType::Object(from))) = rest
            .source_type
            .and_then(|ty| self.represent(self.class_behind(ty)))
        else {
            return Err("an object rest whose source has no known layout".to_owned());
        };
        let exclude = |name: &str| excluded.iter().any(|key| key.is_name(name));
        let from_layout = self.layout_of(id, from).map_err(|why| why.message)?;
        self.copied_keys(id, from, &from_layout, lister, seen)?;
        let keys = if self.hierarchy.names_an_error(from) {
            self.keys_an_errors_copy_takes(id, rest.source, from)?
                .into_iter()
                .map(|(key, _)| key)
                .collect()
        } else {
            self.keys_at(from, &from_layout, rest.source)
        };
        self.no_other_keys_except(id, from, &keys, exclude, lister != Lister::Count)?;
        let taken: Vec<_> = keys.into_iter().filter(|key| !exclude(key)).collect();
        if taken.iter().any(|key| !layout_keys.contains(key)) {
            return Err(
                "an object rest whose source has more own keys than its result layout".to_owned(),
            );
        }
        if lister != Lister::Count
            && !layout_keys
                .iter()
                .filter(|key| taken.contains(key))
                .eq(&taken)
        {
            return Err(
                "an object rest whose source writes its own keys in a different order".to_owned(),
            );
        }
        Ok(())
    }

    fn keys_of_the_layout(&self, owner: TypeId, layout: &Layout) -> Vec<String> {
        self.keys_at(owner, layout, None)
    }

    fn keys_at(&self, owner: TypeId, layout: &Layout, source: Option<NodeId>) -> Vec<String> {
        let fields = self.enumerable_fields(owner, layout);
        let fields = match source {
            Some(source) => self.as_that_literal_writes_them(source, fields),
            None => fields,
        };
        property_order(fields.iter().map(|(_, name)| name.as_str()))
            .into_iter()
            .map(|(_, name)| name)
            .collect()
    }

    /// Whether the copy `literal` makes has the keys `layout_keys`, in that order.
    fn copy_of(
        &mut self,
        id: NodeId,
        literal: NodeId,
        layout_keys: &[String],
        (lister, optional): (Lister, bool),
        seen: &mut Vec<TypeId>,
    ) -> Result<(), String> {
        // JavaScript's order, and the keys whose place depends on whether a
        // source has them.
        let mut written: Vec<String> = Vec::new();
        let mut unsettled: Vec<String> = Vec::new();
        for member in self.children(literal) {
            let keys = if self.kind_of(member) == Some(syntax::SPREAD_ASSIGNMENT) {
                self.keys_a_spread_copies(id, member, (lister, optional), seen)?
            } else {
                self.member_key(member)
                    .and_then(|key| key.public_name().map(|name| (name.to_owned(), false)))
                    .into_iter()
                    .collect()
            };
            for (key, may_lack) in keys {
                if optional && unsettled.contains(&key) {
                    return Err(format!(
                        "a copy whose source may have no `{key}`, which its literal writes again"
                    ));
                }
                if written.contains(&key) {
                    continue;
                }
                if may_lack {
                    unsettled.push(key.clone());
                }
                written.push(key);
            }
        }
        let differs =
            |key: &String| an_error_has(key) && written.contains(key) != layout_keys.contains(key);
        if let Some(key) = written.iter().chain(layout_keys).find(|key| differs(key)) {
            return Err(format!(
                "a copy of an error that may have a `{key}` of its own"
            ));
        }
        if lister == Lister::Count {
            return Ok(());
        }
        let places: Vec<usize> = property_order(written.iter().map(String::as_str))
            .into_iter()
            .filter_map(|(_, name)| layout_keys.iter().position(|key| *key == name))
            .collect();
        if places.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(format!(
                "a copy whose literal writes its keys as `{}`, in an order other than its layout's",
                written.join("`, `")
            ));
        }
        Ok(())
    }

    /// The keys `...source` copies, each with whether a source may lack it.
    fn keys_a_spread_copies(
        &mut self,
        id: NodeId,
        spread: NodeId,
        (lister, optional): (Lister, bool),
        seen: &mut Vec<TypeId>,
    ) -> Result<Vec<(String, bool)>, String> {
        let source = self.children(spread).first().copied();
        let Some(HirType::Managed(ManagedType::Object(from))) = source
            .and_then(|source| self.snapshot.node_types.get(&source).copied())
            .and_then(|ty| self.represent(self.class_behind(ty)))
        else {
            // One with no fields, whose copy is refused where it is made.
            return Ok(Vec::new());
        };
        if self.hierarchy.names_an_error(from) {
            return self.keys_an_errors_copy_takes(id, source, from);
        }
        let Ok(layout) = self.layout_of(id, from) else {
            return Ok(Vec::new());
        };
        self.copied_keys(id, from, &layout, lister, seen)?;
        let keys = self.keys_of_the_layout(from, &layout);
        if optional {
            self.no_other_keys(id, from, &keys)?;
        }
        Ok(keys
            .into_iter()
            .map(|key| {
                let lacks = super::interfaces::property(
                    self.snapshot,
                    from,
                    &PropertyKey::Name(key.clone()),
                )
                .is_some_and(|property| {
                    property.optional && !self.defined_at_construction(property)
                });
                (key, lacks)
            })
            .collect())
    }

    /// The keys a copy of the error `source`, held as `from`, takes: those of its
    /// class where the source makes it, and otherwise those of every class it
    /// may be of, where they are the same.
    fn keys_an_errors_copy_takes(
        &mut self,
        id: NodeId,
        source: Option<NodeId>,
        from: TypeId,
    ) -> Result<Vec<(String, bool)>, String> {
        let made = source.and_then(|source| made_by_new(self, source));
        let keys = if made == Some(from) {
            self.keys_of_errors_alike(id, from, Vec::new())
        } else {
            let added = self.added_keys.clone();
            let known = added.errors.taken.borrow().get(&from).cloned();
            known.unwrap_or_else(|| {
                let keys = self.keys_of_errors_alike(id, from, self.held_as(from));
                added.errors.taken.borrow_mut().insert(from, keys.clone());
                keys
            })
        };
        Ok(keys?.into_iter().map(|key| (key, false)).collect())
    }

    /// The keys of an error of the class `from` and of each of `held`, where
    /// they are the same.
    fn keys_of_errors_alike(
        &mut self,
        id: NodeId,
        from: TypeId,
        mut held: Vec<TypeId>,
    ) -> Result<Vec<String>, String> {
        held.push(from);
        let mut taken: Option<Vec<String>> = None;
        for owner in held {
            // An interface has no objects of its own.
            if owner == from && !self.hierarchy.is_an_error(from) {
                continue;
            }
            let Ok(layout) = self.layout_of(id, owner) else {
                continue;
            };
            let keys: Vec<String> = self
                .keys_of_an_error(owner, &layout, self.enumerable_fields(owner, &layout))
                .map_err(|why| format!("a copy of {why}"))?
                .into_iter()
                .map(|(_, name)| name)
                .collect();
            if taken.as_ref().is_some_and(|taken| *taken != keys) {
                return Err(
                    "a copy of an error that may be of several classes, whose keys differ"
                        .to_owned(),
                );
            }
            taken = Some(keys);
        }
        Ok(taken.unwrap_or_default())
    }

    /// Whether what is held as `from` and copied has no key `from` does not
    /// name.
    ///
    /// Asked only of a copy whose type has an optional property. An object with
    /// more keys may reach any type; for the others the copy is listed, and is
    /// wrong for such an object.
    fn no_other_keys(&mut self, id: NodeId, from: TypeId, keys: &[String]) -> Result<(), String> {
        self.no_other_keys_except(id, from, keys, |_| false, false)
    }

    fn no_other_keys_except(
        &mut self,
        id: NodeId,
        from: TypeId,
        keys: &[String],
        excluded: impl Fn(&str) -> bool,
        check_order: bool,
    ) -> Result<(), String> {
        for held in self.hierarchy.access_families.structural_owners(self, from) {
            if held == from {
                continue;
            }
            let Ok(layout) = self.layout_of(id, held) else {
                continue;
            };
            let its = self.keys_of_the_layout(held, &layout);
            if self.hierarchy.names_an_error(held) {
                if let Some(key) = keys.iter().find(|key| an_error_has(key)) {
                    return Err(format!(
                        "a copy of what may be an error, whose `{key}` may be no key"
                    ));
                }
                if its
                    .iter()
                    .all(|key| an_error_has(key) || keys.contains(key))
                {
                    continue;
                }
            }
            if let Some(other) = its.iter().find(|key| !keys.contains(key) && !excluded(key)) {
                return Err(format!(
                    "a copy of an object that may have the key `{other}`, which its type does not \
                     name"
                ));
            }
            if check_order
                && !its.iter().filter(|key| !excluded(key)).eq(keys
                    .iter()
                    .filter(|key| !excluded(key) && its.contains(key)))
            {
                return Err("a copy whose source may have its keys in a different order".to_owned());
            }
        }
        Ok(())
    }
}
