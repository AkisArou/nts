//! Console's generated inspection walks. The checked source provider owns
//! the rendering and receives typed reads from these layout-specific bodies.

mod array;
mod collection;
mod constructor;
mod intrinsic;
mod object;
mod symbol;
mod table;
mod view;

use std::cell::RefCell;
use std::rc::Rc;

use nts_diagnostics::SourceId;
use nts_semantic_schema::{SemanticSnapshot, SymbolId};
use rustc_hash::FxHashMap;

use super::host_builtins::ConsoleMethod;
use super::{
    Absent, ArrayFill, BinOp, Callee, Copy, Diagnostic, Enumerated, Facts, Func, FuncBuilder,
    HirType, LayoutCollector, Lowered, LoweringSnapshot, ManagedType, Native, NodeId, OpKind,
    Origin, Param, ParamShape, Shared, Terminator, TypeId, TypeKind, ValueId, class_symbol, syntax,
};
use crate::hir::{array_helpers::ArrayOp, tags};

const PROVIDER: &str = "@nts/node-inspect";
const TEXT: HirType = HirType::Managed(ManagedType::String);

fn inspection_source(source: &nts_diagnostics::SourceFile) -> bool {
    source
        .bundled
        .as_ref()
        .is_some_and(|text| text.provider == PROVIDER)
}

pub(super) fn files(snapshot: &SemanticSnapshot) -> impl Iterator<Item = SourceId> + '_ {
    (0u32..)
        .zip(&snapshot.sources)
        .filter_map(|(index, source)| inspection_source(source).then_some(SourceId(index)))
}

fn from_inspection(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let source = &snapshot.sources[snapshot.nodes[node.0 as usize].origin.location.file.0 as usize];
    inspection_source(source)
}

pub(super) fn identity_type(snapshot: &SemanticSnapshot, symbol: SymbolId) -> bool {
    let record = &snapshot.symbols[symbol.0 as usize];
    record.name.public_name() == Some("InspectIdentity")
        && record
            .declarations
            .iter()
            .any(|&node| from_inspection(snapshot, node))
}

/// Keep the same bits as the other own-key consumers, including the fields
/// of nested layouts that the compiler can visit without a source access.
pub(super) fn optional_keys(
    probe: &FuncBuilder<'_>,
    keys: &mut rustc_hash::FxHashSet<String>,
    symbols: &mut rustc_hash::FxHashSet<TypeId>,
) {
    if probe.inspect_entry("inspectCreate").is_none() {
        return;
    }
    let mut pending = Vec::new();
    for index in 0..probe.snapshot.nodes.len() {
        let Ok(index) = u32::try_from(index) else {
            break;
        };
        let Some(call) = probe.call_site(NodeId(index)) else {
            continue;
        };
        if probe.console_method(call.callee) == Some(ConsoleMethod::Log) {
            pending.extend(
                call.arguments(probe)
                    .iter()
                    .filter_map(|node| probe.snapshot.node_types.get(node).copied()),
            );
        }
    }
    let mut visited = rustc_hash::FxHashSet::default();
    while let Some(ty) = pending.pop() {
        if !visited.insert(ty) {
            continue;
        }
        if matches!(
            probe.snapshot.provided_name(ty),
            Some("Map" | "ReadonlyMap" | "Set" | "ReadonlySet")
        ) {
            pending.extend(
                probe
                    .snapshot
                    .type_arguments
                    .get(&ty)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
            continue;
        }
        match &probe.snapshot.types[ty.0 as usize].kind {
            TypeKind::Object { properties } => {
                for property in properties {
                    match &property.name {
                        super::PropertyKey::Symbol(symbol) => {
                            if property.optional {
                                symbols.insert(*symbol);
                            }
                        }
                        key if property.optional => {
                            if let Some(name) = key.public_name() {
                                keys.insert(name.to_owned());
                            }
                        }
                        _ => {}
                    }
                    pending.push(property.ty);
                }
            }
            TypeKind::Array(element) => pending.push(*element),
            TypeKind::Union(members) => pending.extend(members),
            TypeKind::Tuple(tuple) => pending.extend(&tuple.elements),
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct Entries(FxHashMap<String, NodeId>);

impl Entries {
    fn collect(snapshot: &SemanticSnapshot) -> Self {
        let entries = snapshot
            .modules
            .iter()
            .filter(|module| {
                let source = &snapshot.sources[module.file.0 as usize];
                source.display_path.file_name() == Some("inspect-compiled.ts")
                    && inspection_source(source)
            })
            .flat_map(|module| &module.exports)
            .filter_map(|(name, symbol)| {
                let symbol = snapshot.symbols[symbol.0 as usize]
                    .aliased
                    .unwrap_or(*symbol);
                let declaration = snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .iter()
                    .find(|&&node| {
                        nts_semantic_schema::walk::kind_of(snapshot, node)
                            == Some(syntax::FUNCTION_DECLARATION)
                    })?;
                Some((name.clone(), *declaration))
            })
            .collect();
        Self(entries)
    }
}

/// One walk per storage shape and checked child types. Child types supply
/// nested descriptions and the meaning of a null reference in a typed slot.
#[derive(Clone, PartialEq, Eq)]
struct Shape {
    held: HirType,
    children: [Option<TypeId>; 2],
}

#[derive(Clone)]
struct Walk {
    name: String,
    shape: Shape,
    state: HirType,
    site: NodeId,
    hidden: bool,
}

#[derive(Clone, Default)]
pub(super) struct Registry(Rc<RefCell<Vec<Walk>>>);

#[derive(Clone, Copy)]
struct Frame {
    site: NodeId,
    state: ValueId,
    depth: ValueId,
    hidden: bool,
}

#[derive(Clone, Copy)]
enum Format {
    Array,
    Object,
    Dictionary { null_proto: ValueId },
    View { name: ValueId, prefix: ValueId },
    Named { name: ValueId, prefix: ValueId },
}

impl FuncBuilder<'_> {
    pub(super) fn console_walks(&self, arguments: &[NodeId]) -> bool {
        self.inspect_entry("inspectCreate").is_some()
            && arguments.iter().any(|&argument| {
                let inner =
                    nts_semantic_schema::walk::through_value_wrappers(self.snapshot, argument);
                std::iter::once(argument)
                    .chain(inner)
                    .any(|node| match self.type_of(node) {
                        Some(HirType::Managed(
                            ManagedType::Array(_)
                            | ManagedType::Map(..)
                            | ManagedType::Set(_)
                            | ManagedType::View(_)
                            | ManagedType::Buffer
                            | ManagedType::Date
                            | ManagedType::RegExp,
                        )) => true,
                        Some(HirType::Managed(ManagedType::Table(key, _))) => *key == TEXT,
                        Some(HirType::Managed(ManagedType::Object(owner))) => {
                            self.inspects_object(owner) || self.inspects_callable(owner)
                        }
                        _ => false,
                    })
            })
    }

    pub(super) fn inspect_quoted_argument(
        &mut self,
        site: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let absent = self.absence_at_excluding(site, &TEXT, false);
        self.inspect_with_presence(site, value, absent, |builder| {
            let depth = builder.inspect_number(0.0, site);
            builder.inspect_call(site, "inspectString", vec![value, depth])
        })
    }

    pub(super) fn console_callable_operand(&self, value: ValueId) -> bool {
        self.console_callable_type(value)
            .is_some_and(|owner| self.inspects_callable(owner))
    }

    fn inspect_entry(&self, name: &str) -> Option<NodeId> {
        self.snapshot
            .inspect_entries
            .get_or_init(|| Entries::collect(self.snapshot))
            .0
            .get(name)
            .copied()
    }

    pub(super) fn inspect_call(
        &mut self,
        site: NodeId,
        name: &str,
        args: Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let entry = self.inspect_entry(name).ok_or_else(|| {
            self.unsupported(
                site,
                &format!("a console inspection without its `{name}` source entry"),
            )
        })?;
        let callee = self.emitted_callee_name(Some(entry), entry)?;
        let ty = self
            .declared_result_type(entry)
            .and_then(|ty| self.represent(ty))
            .ok_or_else(|| {
                self.unsupported(site, "an inspection entry with an unrepresentable result")
            })?;
        Ok(self.inspect_direct(site, callee, args, ty))
    }

    fn inspect_direct(
        &mut self,
        site: NodeId,
        name: String,
        args: Vec<ValueId>,
        ty: HirType,
    ) -> ValueId {
        self.push(
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                frame: None,
            },
            ty,
            self.origin(site),
        )
    }

    pub(super) fn inspect_aggregate(
        &mut self,
        site: NodeId,
        value: ValueId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        self.inspect_aggregate_at_depth(site, value, None)
    }

    pub(super) fn inspect_aggregate_at_depth(
        &mut self,
        site: NodeId,
        value: ValueId,
        max_depth: Option<u8>,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let source = self.snapshot.node_types.get(&site).copied();
        let value = match self.values[value.0 as usize].kind {
            OpKind::Erase {
                value: inner,
                absent: Absent::Impossible,
                ..
            } => inner,
            _ => value,
        };
        let ty = self.values[value.0 as usize].ty.clone();
        match &ty {
            HirType::Managed(
                ManagedType::Array(_)
                | ManagedType::Map(..)
                | ManagedType::Set(_)
                | ManagedType::View(_)
                | ManagedType::Buffer
                | ManagedType::Date
                | ManagedType::RegExp,
            ) => {}
            HirType::Managed(ManagedType::Table(key, _)) if **key == TEXT => {}
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_callable(*owner) => {}
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_object(*owner) => {}
            _ => return None,
        }
        if let Some(word) = self.inspect_constant_absence(value) {
            return Some(Ok(self.inspect_text(word, site)));
        }
        self.inspect_entry("inspectCreate")?;
        if let Some(kind) = self.fresh_empty_inspected_collection(site, &ty) {
            let name = self.inspect_text(kind, site);
            return Some(self.inspect_call(site, "inspectEmptyCollection", vec![name]));
        }
        Some((|| {
            let state = if let Some(maximum) = max_depth {
                let maximum = self.inspect_number(f64::from(maximum), site);
                self.inspect_call(site, "inspectCreateAtDepth", vec![maximum])?
            } else {
                self.inspect_call(site, "inspectCreate", vec![])?
            };
            let depth = self.inspect_number(0.0, site);
            let original = nts_semantic_schema::walk::through_value_wrappers(self.snapshot, site)
                .unwrap_or(site);
            let source = if original == site {
                source
            } else {
                // A type-only wrapper can hide the child types without changing
                // the aggregate's storage. Keep the inner absence contract.
                self.snapshot
                    .node_types
                    .get(&original)
                    .copied()
                    .filter(|&inner| self.represent(inner).as_ref() == Some(&ty))
                    .or(source)
            };
            let absent = self.absence_at_excluding(original, &ty, false);
            let absent = if absent == Absent::Impossible && original != site {
                self.absence_at_excluding(site, &ty, false)
            } else {
                absent
            };
            self.inspect_child(
                Frame {
                    site,
                    state,
                    depth,
                    hidden: max_depth == Some(4),
                },
                value,
                source,
                absent,
            )
        })())
    }

    /// A type assertion does not make an absent value an object. Read the
    /// constant through a tag or payload projection before touching fields.
    fn inspect_constant_absence(&self, mut value: ValueId) -> Option<&'static str> {
        loop {
            match self.values[value.0 as usize].kind {
                OpKind::ConstNull => return Some("null"),
                OpKind::ConstUndefined => return Some("undefined"),
                OpKind::Erase { value: inner, .. } | OpKind::Unerase { value: inner, .. } => {
                    value = inner;
                }
                _ => return None,
            }
        }
    }

    fn inspects_object(&self, owner: TypeId) -> bool {
        self.hierarchy.is_an_error(owner)
            || matches!(
                self.snapshot
                    .types
                    .get(owner.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Object { .. })
            )
    }

    fn inspect_child(
        &mut self,
        frame: Frame,
        value: ValueId,
        source: Option<TypeId>,
        absent: Absent,
    ) -> Result<ValueId, Diagnostic> {
        self.inspect_with_presence(frame.site, value, absent, |builder| {
            builder.inspect_present(frame, value, source)
        })
    }

    fn inspect_with_presence(
        &mut self,
        site: NodeId,
        value: ValueId,
        absent: Absent,
        inspect: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let is_missing = (absent != Absent::Impossible)
            .then(|| self.absence_of(site, value))
            .flatten();
        let Some(is_missing) = is_missing else {
            return inspect(self);
        };
        let (missing, present, join) = (self.new_block(), self.new_block(), self.new_block());
        self.inspect_branch(is_missing, missing, present);
        self.switch_to(missing);
        let word = if absent == Absent::Null {
            "null"
        } else {
            "undefined"
        };
        let word = self.push(OpKind::ConstString(word.into()), TEXT, origin.clone());
        self.inspect_jump(join, vec![word]);
        self.switch_to(present);
        let text = inspect(self)?;
        self.inspect_jump(join, vec![text]);
        let result = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        Ok(result)
    }

    fn inspect_present(
        &mut self,
        frame: Frame,
        value: ValueId,
        source: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let held = self.values[value.0 as usize].ty.clone();
        match held {
            HirType::Managed(ManagedType::String) => {
                self.inspect_call(site, "inspectString", vec![value, frame.depth])
            }
            HirType::Void => Ok(self.inspect_text("undefined", site)),
            HirType::Bool
            | HirType::BigInt
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::Managed(ManagedType::Symbol) => self.inspected(site, value),
            HirType::Erased => self.inspect_erased(frame, value, source),
            HirType::Managed(ManagedType::Date) => self.inspect_date(site, value),
            HirType::Managed(ManagedType::RegExp) => self.inspect_regexp(frame, value),
            HirType::Managed(ManagedType::Table(ref key, _)) if **key == TEXT => {
                let entry = self.inspect_table_entry_type(source);
                Ok(self.inspect_walk(
                    frame,
                    value,
                    Shape {
                        held,
                        children: [entry, None],
                    },
                ))
            }
            HirType::Managed(ManagedType::Array(_)) => {
                let element = source.and_then(|ty| self.inspect_element_type(ty));
                Ok(self.inspect_walk(
                    frame,
                    value,
                    Shape {
                        held,
                        children: [element, None],
                    },
                ))
            }
            HirType::Managed(ManagedType::Map(..) | ManagedType::Set(_)) => {
                let children = self.inspect_collection_types(source);
                Ok(self.inspect_walk(frame, value, Shape { held, children }))
            }
            HirType::Managed(ManagedType::View(_) | ManagedType::Buffer) => Ok(self.inspect_walk(
                frame,
                value,
                Shape {
                    held,
                    children: [None; 2],
                },
            )),
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_callable(owner) => {
                self.inspect_callable(frame, value, owner)
            }
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_object(owner) => {
                Ok(self.inspect_object_value(frame, value, owner))
            }
            _ => Err(self.unsupported(
                site,
                "an aggregate member without a console inspection walk",
            )),
        }
    }

    fn inspect_element_type(&self, ty: TypeId) -> Option<TypeId> {
        let mut elements = self.parts_of(ty).present.into_iter().filter_map(|part| {
            match &self.snapshot.types[part.0 as usize].kind {
                TypeKind::Array(element) => Some(*element),
                TypeKind::Tuple(tuple) => {
                    let first = *tuple.elements.first()?;
                    tuple
                        .elements
                        .iter()
                        .all(|element| *element == first)
                        .then_some(first)
                }
                _ => None,
            }
        });
        let first = elements.next()?;
        elements.all(|element| element == first).then_some(first)
    }

    fn inspect_erased(
        &mut self,
        frame: Frame,
        value: ValueId,
        source: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let scalar = |ty: TypeId| {
            matches!(
                self.snapshot.types[ty.0 as usize].kind,
                TypeKind::String
                    | TypeKind::Never
                    | TypeKind::TemplateLiteral { .. }
                    | TypeKind::Number
                    | TypeKind::Boolean
                    | TypeKind::BigInt
                    | TypeKind::Symbol
                    | TypeKind::UniqueSymbol
                    | TypeKind::Literal(_)
            )
        };
        let Some(source) = source else {
            return Err(self.unsupported(
                site,
                "an erased aggregate member without a console inspection walk",
            ));
        };
        let mut objects = Vec::new();
        let mut collections = Vec::new();
        for ty in self.parts_of(source).present {
            if scalar(ty) {
                continue;
            }
            if self.inspects_object(ty) && self.inspect_native_kind(ty).is_none() {
                objects.push(ty);
                continue;
            }
            let Some(kind) = self.inspect_native_kind(ty) else {
                return Err(self.unsupported(
                    site,
                    "an erased aggregate member without a console inspection walk",
                ));
            };
            if collections.iter().any(|&(existing, _)| existing == kind) {
                return Err(self.unsupported(site, "a console inspection of differently typed collections with the same runtime kind"));
            }
            collections.push((kind, ty));
        }
        if objects.is_empty() && collections.is_empty() {
            return self.inspect_tagged_scalar(frame, value);
        }
        self.inspect_erased_aggregates(frame, value, &objects, &collections)
    }

    fn inspect_native_kind(&self, ty: TypeId) -> Option<Native> {
        match self.represent(ty)? {
            HirType::Managed(ManagedType::Array(_)) => Some(Native::Array),
            HirType::Managed(ManagedType::Map(..)) => Some(Native::Map),
            HirType::Managed(ManagedType::Set(_)) => Some(Native::Set),
            HirType::Managed(ManagedType::Date) => Some(Native::Date),
            HirType::Managed(ManagedType::RegExp) => Some(Native::RegExp),
            _ => None,
        }
    }

    fn inspect_erased_aggregates(
        &mut self,
        frame: Frame,
        value: ValueId,
        owners: &[TypeId],
        collections: &[(Native, TypeId)],
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let join = self.new_block();
        for &(kind, ty) in collections {
            let test = self.native_test(kind, value, &origin);
            let (matches, next) = (self.new_block(), self.new_block());
            self.inspect_branch(test, matches, next);
            self.switch_to(matches);
            let held = self
                .represent(ty)
                .expect("a native inspection kind has a representation");
            let collection = self.push(OpKind::unerase(value), held, origin.clone());
            let rendered = self.inspect_present(frame, collection, Some(ty))?;
            self.inspect_jump(join, vec![rendered]);
            self.switch_to(next);
        }
        for owner in self.inspect_object_cases(owners) {
            let test = self.inspect_object_test(site, value, owner);
            let (matches, next) = (self.new_block(), self.new_block());
            self.inspect_branch(test, matches, next);
            self.switch_to(matches);
            let rendered = self.inspect_exact_object(frame, value, owner);
            self.inspect_jump(join, vec![rendered]);
            self.switch_to(next);
        }
        let text = self.inspect_tagged_scalar(frame, value)?;
        self.inspect_jump(join, vec![text]);
        let text = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        Ok(text)
    }

    fn inspect_tagged_scalar(
        &mut self,
        frame: Frame,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let tag_type = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(OpKind::TagOf { value }, tag_type.clone(), origin.clone());
        let string = self.push(
            OpKind::ConstInt(i128::from(tags::STRING)),
            tag_type,
            origin.clone(),
        );
        let string = self.inspect_bin(site, BinOp::Eq, tag, string, HirType::Bool);
        let (quoted, primitive, join) = (self.new_block(), self.new_block(), self.new_block());
        self.inspect_branch(string, quoted, primitive);
        self.switch_to(quoted);
        let payload = self.push(OpKind::unerase(value), TEXT, origin.clone());
        let quoted = self.inspect_call(site, "inspectString", vec![payload, frame.depth])?;
        self.inspect_jump(join, vec![quoted]);
        self.switch_to(primitive);
        let text = self.call_runtime("nts_value_inspect", vec![value], TEXT, &origin);
        self.inspect_jump(join, vec![text]);
        let text = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        Ok(text)
    }

    fn inspect_walk(&mut self, frame: Frame, value: ValueId, shape: Shape) -> ValueId {
        let state = self.values[frame.state.0 as usize].ty.clone();
        let name = {
            let mut walks = self.inspections.0.borrow_mut();
            if let Some(walk) = walks.iter().find(|walk| {
                walk.shape == shape && walk.state == state && walk.hidden == frame.hidden
            }) {
                walk.name.clone()
            } else {
                let name = format!("¢inspect{}", walks.len());
                walks.push(Walk {
                    name: name.clone(),
                    shape,
                    state,
                    site: frame.site,
                    hidden: frame.hidden,
                });
                name
            }
        };
        self.inspect_direct(
            frame.site,
            name,
            vec![value, frame.state, frame.depth],
            TEXT,
        )
    }

    /// The walk calls enter before reading children. Empty values print their
    /// delimiters at any depth; a repeated ancestor prints its reference.
    fn inspect_enter(
        &mut self,
        frame: Frame,
        value: ValueId,
        empty: ValueId,
        format: Format,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let identity = self.push(
            OpKind::Convert(value),
            HirType::Managed(ManagedType::Identity),
            self.origin(site),
        );
        let early = match format {
            Format::Dictionary { null_proto } => self.inspect_call(
                site,
                "inspectDictionaryEnter",
                vec![frame.state, identity, frame.depth, empty, null_proto],
            )?,
            Format::View { name, prefix } => self.inspect_call(
                site,
                "inspectViewEnter",
                vec![frame.state, identity, frame.depth, name, prefix, empty],
            )?,
            Format::Named { name, prefix } => self.inspect_call(
                site,
                "inspectNamedEnter",
                vec![frame.state, identity, frame.depth, name, prefix, empty],
            )?,
            Format::Array | Format::Object => {
                let array = self.inspect_bool(matches!(format, Format::Array), site);
                self.inspect_call(
                    site,
                    "inspectEnter",
                    vec![frame.state, identity, frame.depth, array, empty],
                )?
            }
        };
        let length = self.push(OpKind::Length(early), HirType::NUMBER, self.origin(site));
        let zero = self.inspect_number(0.0, site);
        let complete = self.inspect_bin(site, BinOp::Ne, length, zero, HirType::Bool);
        let (done, children) = (self.new_block(), self.new_block());
        self.inspect_branch(complete, done, children);
        self.switch_to(done);
        self.terminate(Terminator::Return(Some(early)));
        self.switch_to(children);
        Ok(identity)
    }

    fn inspect_property_source(&self, owner: TypeId, key: &super::PropertyKey) -> Option<TypeId> {
        let TypeKind::Object { properties } = &self.snapshot.types.get(owner.0 as usize)?.kind
        else {
            return None;
        };
        properties
            .iter()
            .find(|property| property.name == *key)
            .map(|property| property.ty)
    }

    fn inspect_deeper(&mut self, frame: Frame) -> Frame {
        let one = self.inspect_number(1.0, frame.site);
        Frame {
            depth: self.inspect_bin(frame.site, BinOp::Add, frame.depth, one, HirType::NUMBER),
            ..frame
        }
    }

    fn inspect_output(&mut self, site: NodeId) -> ValueId {
        let zero = self.inspect_number(0.0, site);
        self.push(
            OpKind::ArrayNew {
                length: zero,
                fill: ArrayFill::Holes,
                region: None,
            },
            HirType::Managed(ManagedType::Array(Box::new(TEXT))),
            self.origin(site),
        )
    }

    fn inspect_append(&mut self, site: NodeId, output: ValueId, text: ValueId) {
        let name = crate::hir::array_helpers::helper(
            ArrayOp::Push,
            crate::hir::array_helpers::Slots::References,
        );
        if let Some(name) = name {
            self.call_runtime(
                name,
                vec![output, text],
                HirType::NUMBER,
                &self.origin(site),
            );
        }
    }

    fn inspect_number(&mut self, value: f64, site: NodeId) -> ValueId {
        self.push(
            OpKind::ConstFloat(value),
            HirType::NUMBER,
            self.origin(site),
        )
    }

    fn inspect_text(&mut self, value: &str, site: NodeId) -> ValueId {
        self.push(
            OpKind::ConstString(value.to_owned().into()),
            TEXT,
            self.origin(site),
        )
    }

    fn inspect_bool(&mut self, value: bool, site: NodeId) -> ValueId {
        self.push(OpKind::ConstBool(value), HirType::Bool, self.origin(site))
    }

    fn inspect_bin(
        &mut self,
        site: NodeId,
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
        ty: HirType,
    ) -> ValueId {
        self.push(OpKind::Binary { op, lhs, rhs }, ty, self.origin(site))
    }

    fn inspect_branch(&mut self, cond: ValueId, yes: super::BlockId, no: super::BlockId) {
        self.terminate(Terminator::Branch {
            cond,
            then_target: yes,
            else_target: no,
            then_args: vec![],
            else_args: vec![],
        });
    }

    fn inspect_jump(&mut self, target: super::BlockId, args: Vec<ValueId>) {
        self.terminate(Terminator::Jump { target, args });
    }
}

pub(super) fn lower_walks(
    layouts: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    let view_classes = std::cell::OnceCell::new();
    for index in 0.. {
        let Some(walk) = shared.inspections.0.borrow().get(index).cloned() else {
            break;
        };
        let mut builder = shared.builder(
            snapshot,
            super::NO_FOREIGN.get_or_init(FxHashMap::default),
            Copy::default(),
        );
        let view_classes =
            matches!(walk.shape.held, HirType::Managed(ManagedType::View(_))).then(|| {
                view_classes.get_or_init(|| {
                    super::expression_types::collect_view_classes(&builder, &lowered.program)
                })
            });
        match write(&mut builder, &walk, view_classes) {
            Ok(function) => lowered.program.funcs.push(function),
            Err(diagnostic) => {
                lowered
                    .program
                    .uncompiled
                    .push(crate::hir::Uncompiled::refused(
                        walk.name,
                        diagnostic.message.clone(),
                    ));
                lowered.diagnostics.push(diagnostic);
            }
        }
        builder.harvest(wanted, &mut lowered.arrivals);
        layouts.collect(&mut lowered.program, builder.layouts.into_layouts());
    }
    table::discard_unobserved_prototypes(&mut lowered.program, &shared.inspections);
}

pub(super) fn refuse_hidden_errors(lowered: &mut Lowered, shared: &Shared) {
    let walks = shared.inspections.0.borrow();
    let error_walks: rustc_hash::FxHashSet<_> = walks
        .iter()
        .filter_map(|walk| match walk.shape.held {
            HirType::Managed(ManagedType::Object(owner)) if shared.hierarchy.is_an_error(owner) => {
                Some(walk.name.as_str())
            }
            _ => None,
        })
        .collect();
    if error_walks.is_empty() {
        return;
    }
    let refused = crate::hir::memory::hidden_field_readers(
        &lowered.program,
        |name| name.starts_with("¢inspect"),
        |name| error_walks.contains(name),
        &["cause", "errors"],
    );
    if refused.is_empty() {
        return;
    }
    let mut cut = rustc_hash::FxHashSet::default();
    for ((function, value), field) in refused {
        let function = &lowered.program.funcs[function];
        if !cut.insert(function.name.clone()) {
            continue;
        }
        let field = if field == "cause" {
            "Error.cause"
        } else {
            "AggregateError.errors"
        };
        let message = format!(
            "console inspection of hidden `{field}` without its managed layout is not supported by this lowering yet"
        );
        lowered.diagnostics.push(Diagnostic::error(
            "NTS1001",
            message.clone(),
            function.value(value).origin.location,
        ));
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(
                function.name.clone(),
                message,
            ));
    }
    lowered
        .program
        .funcs
        .retain(|func| !cut.contains(&func.name));
}

fn write(
    builder: &mut FuncBuilder<'_>,
    walk: &Walk,
    view_classes: Option<&crate::hir::ViewClasses>,
) -> Result<Func, Diagnostic> {
    let origin = builder.origin(walk.site);
    let params = [
        ("object", walk.shape.held.clone()),
        ("state", walk.state.clone()),
        ("depth", HirType::NUMBER),
    ];
    let (params, values): (Vec<_>, Vec<_>) = (0..)
        .zip(params)
        .map(|(index, (name, ty))| {
            let value = builder.push(OpKind::Param(index), ty.clone(), origin.clone());
            let param = inspection_param(name, ty, &origin);
            (param, value)
        })
        .unzip();
    let frame = Frame {
        site: walk.site,
        state: values[1],
        depth: values[2],
        hidden: walk.hidden,
    };
    builder.returns = TEXT;
    let answer = match &walk.shape.held {
        HirType::Managed(ManagedType::Array(element)) => {
            builder.inspect_array(frame, values[0], element, walk.shape.children[0])?
        }
        HirType::Managed(ManagedType::Map(..) | ManagedType::Set(_)) => {
            builder.inspect_collection(frame, values[0], &walk.shape)?
        }
        HirType::Managed(ManagedType::Table(_, entry)) => {
            builder.inspect_dictionary(frame, values[0], entry, walk.shape.children[0])?
        }
        HirType::Managed(ManagedType::View(kind)) => builder.inspect_view(
            frame,
            values[0],
            *kind,
            view_classes.expect("a view inspection has the program's view classes"),
        )?,
        HirType::Managed(ManagedType::Buffer) => builder.inspect_buffer(frame, values[0])?,
        HirType::Managed(ManagedType::Object(owner)) if crate::hir::is_class_token(*owner) => {
            builder.inspect_constructor_fields(frame, values[0], *owner)?
        }
        HirType::Managed(ManagedType::Object(owner)) => {
            builder.inspect_object(frame, values[0], *owner)?
        }
        _ => unreachable!("inspection walk requires an aggregate"),
    };
    builder.terminate(Terminator::Return(Some(answer)));
    Ok(builder.finish(walk.name.clone(), params, TEXT, origin, false))
}

fn inspection_param(name: &str, ty: HirType, origin: &Origin) -> Param {
    Param {
        name: name.to_owned(),
        shape: ParamShape::Ordinary,
        ty,
        origin: origin.clone(),
        known: Facts::TOP,
        written: None,
    }
}
