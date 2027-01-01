//! Console's generated inspection walks. The checked source provider owns
//! the rendering and receives typed reads from these layout-specific bodies.

mod array;
mod collection;

use std::cell::RefCell;
use std::rc::Rc;

use nts_diagnostics::SourceId;
use nts_semantic_schema::{SemanticSnapshot, SymbolId};
use rustc_hash::FxHashMap;

use super::host_builtins::ConsoleMethod;
use super::{
    Absent, ArrayFill, BinOp, Callee, Copy, Diagnostic, Enumerated, Facts, Func, FuncBuilder,
    HirType, LayoutCollector, Lowered, LoweringSnapshot, ManagedType, NodeId, OpKind, Origin,
    Param, ParamShape, Shared, Terminator, TypeId, TypeKind, ValueId, class_symbol, syntax,
};
use crate::hir::{ClassTest, array_helpers::ArrayOp, tags};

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
pub(super) fn optional_keys(probe: &FuncBuilder<'_>, keys: &mut rustc_hash::FxHashSet<String>) {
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
                    if let Some(name) = property.name.public_name() {
                        if property.optional {
                            keys.insert(name.to_owned());
                        }
                        pending.push(property.ty);
                    }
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

/// A walk reads an aggregate at its runtime storage type. An array's checked
/// element type also supplies the meaning of its null reference.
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
}

#[derive(Clone, Default)]
pub(super) struct Registry(Rc<RefCell<Vec<Walk>>>);

#[derive(Clone, Copy)]
struct Frame {
    site: NodeId,
    state: ValueId,
    depth: ValueId,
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
                            ManagedType::Array(_) | ManagedType::Map(..) | ManagedType::Set(_),
                        )) => true,
                        Some(HirType::Managed(ManagedType::Object(owner))) => {
                            self.inspects_plain(owner)
                        }
                        _ => false,
                    })
            })
    }

    fn inspect_entry(&self, name: &str) -> Option<NodeId> {
        self.snapshot
            .inspect_entries
            .get_or_init(|| Entries::collect(self.snapshot))
            .0
            .get(name)
            .copied()
    }

    fn inspect_call(
        &mut self,
        site: NodeId,
        name: &str,
        args: Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let entry = self.inspect_entry(name).ok_or_else(|| {
            self.unsupported(site, "a console inspection without its source provider")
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
                ManagedType::Array(_) | ManagedType::Map(..) | ManagedType::Set(_),
            ) => {}
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_plain(*owner) => {}
            _ => return None,
        }
        if let Some(word) = self.inspect_constant_absence(value) {
            return Some(Ok(self.inspect_text(word, site)));
        }
        self.inspect_entry("inspectCreate")?;
        Some((|| {
            let state = self.inspect_call(site, "inspectCreate", vec![])?;
            let depth = self.inspect_number(0.0, site);
            let original = nts_semantic_schema::walk::through_value_wrappers(self.snapshot, site)
                .unwrap_or(site);
            let absent = self.absence_at_excluding(original, &ty, false);
            let absent = if absent == Absent::Impossible && original != site {
                self.absence_at_excluding(site, &ty, false)
            } else {
                absent
            };
            self.inspect_child(Frame { site, state, depth }, value, source, absent)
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

    fn inspects_plain(&self, owner: TypeId) -> bool {
        !self.hierarchy.is_an_error(owner)
            && class_symbol(self.snapshot, owner).is_none()
            && matches!(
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
        let origin = self.origin(frame.site);
        let is_missing = (absent != Absent::Impossible)
            .then(|| self.absence_of(frame.site, value))
            .flatten();
        let Some(is_missing) = is_missing else {
            return self.inspect_present(frame, value, source);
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
        let text = self.inspect_present(frame, value, source)?;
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
            HirType::Managed(ManagedType::Object(owner)) if self.inspects_plain(owner) => Ok(self
                .inspect_walk(
                    frame,
                    value,
                    Shape {
                        held,
                        children: [None; 2],
                    },
                )),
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
        for ty in self.parts_of(source).present {
            if scalar(ty) {
                continue;
            }
            if !self.inspects_plain(ty) {
                return Err(self.unsupported(
                    site,
                    "an erased aggregate member without a console inspection walk",
                ));
            }
            objects.push(ty);
        }
        if objects.is_empty() {
            return self.inspect_tagged_scalar(frame, value);
        }
        self.inspect_erased_objects(frame, value, &objects)
    }

    fn inspect_erased_objects(
        &mut self,
        frame: Frame,
        value: ValueId,
        owners: &[TypeId],
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let join = self.new_block();
        for &owner in owners {
            let test = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: vec![owner],
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (matches, next) = (self.new_block(), self.new_block());
            self.inspect_branch(test, matches, next);
            self.switch_to(matches);
            let held = HirType::Managed(ManagedType::Object(owner));
            let object = self.push(OpKind::unerase(value), held.clone(), origin.clone());
            let rendered = self.inspect_walk(
                frame,
                object,
                Shape {
                    held,
                    children: [None; 2],
                },
            );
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
            if let Some(walk) = walks
                .iter()
                .find(|walk| walk.shape == shape && walk.state == state)
            {
                walk.name.clone()
            } else {
                let name = format!("¢inspect{}", walks.len());
                walks.push(Walk {
                    name: name.clone(),
                    shape,
                    state,
                    site: frame.site,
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
        label: Option<(ValueId, ValueId)>,
        array: bool,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let identity = self.push(
            OpKind::Convert(value),
            HirType::Managed(ManagedType::Identity),
            self.origin(site),
        );
        let early = if let Some((name, prefix)) = label {
            self.inspect_call(
                site,
                "inspectNamedEnter",
                vec![frame.state, identity, frame.depth, name, prefix, empty],
            )?
        } else {
            let array = self.inspect_bool(array, site);
            self.inspect_call(
                site,
                "inspectEnter",
                vec![frame.state, identity, frame.depth, array, empty],
            )?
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

    fn inspect_object(&mut self, frame: Frame, object: ValueId) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let own = self
            .fixed_own_keys(site, site, object, true)
            .ok_or_else(|| {
                self.unsupported(
                    site,
                    "a console inspection without one proved own-key layout",
                )
            })?;
        if self
            .held_as(own.owner)
            .into_iter()
            .any(|owner| !self.inspects_plain(owner))
            || own
                .layout
                .fields
                .iter()
                .any(|field| matches!(field.name, super::PropertyKey::Symbol(_)))
        {
            return Err(
                self.unsupported(site, "a class instance or symbol key in console inspection")
            );
        }
        let origin = self.origin(site);
        let present = self.own_key_presence(object, &own.keys, &origin);
        let count = self.count_present_keys(&present, &origin);
        let zero = self.inspect_number(0.0, site);
        let empty = self.inspect_bin(site, BinOp::Eq, count, zero, HirType::Bool);
        let identity = self.inspect_enter(frame, object, empty, None, false)?;
        let output = self.inspect_output(site);
        let children = self.inspect_deeper(frame);
        for (key, present) in own.keys.iter().zip(present) {
            let include = present.map(|test| {
                let (yes, join) = (self.new_block(), self.new_block());
                self.inspect_branch(test, yes, join);
                self.switch_to(yes);
                join
            });
            let Enumerated::Slot(slot) = key.from else {
                return Err(self.unsupported(site, "an accessor or method in a console inspection"));
            };
            let field = &own.layout.fields[slot];
            let ty = field.ty.clone();
            let source = self.inspect_property_type(own.owner, &key.name);
            let mut absent = source.map_or(Absent::Impossible, |ty_id| {
                self.absence_of_type(ty_id, &ty, false)
            });
            if absent == Absent::Impossible
                && key.bit.is_some()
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
            let value = self.inspect_child(children, value, source, absent)?;
            let name = self.inspect_text(&key.name, site);
            let text = self.inspect_call(site, "inspectProperty", vec![name, value])?;
            self.inspect_append(site, output, text);
            if let Some(join) = include {
                self.inspect_jump(join, vec![]);
                self.switch_to(join);
            }
        }
        let no = self.inspect_bool(false, site);
        self.inspect_call(
            site,
            "inspectLeave",
            vec![frame.state, identity, frame.depth, output, no, no, no],
        )
    }

    fn inspect_property_type(&self, owner: TypeId, key: &str) -> Option<TypeId> {
        let TypeKind::Object { properties } = &self.snapshot.types.get(owner.0 as usize)?.kind
        else {
            return None;
        };
        properties
            .iter()
            .find(|property| property.name.public_name() == Some(key))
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
    for index in 0.. {
        let Some(walk) = shared.inspections.0.borrow().get(index).cloned() else {
            break;
        };
        let mut builder = shared.builder(
            snapshot,
            super::NO_FOREIGN.get_or_init(FxHashMap::default),
            Copy::default(),
        );
        match write(&mut builder, &walk) {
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
}

fn write(builder: &mut FuncBuilder<'_>, walk: &Walk) -> Result<Func, Diagnostic> {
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
    };
    builder.returns = TEXT;
    let answer = match &walk.shape.held {
        HirType::Managed(ManagedType::Array(element)) => {
            builder.inspect_array(frame, values[0], element, walk.shape.children[0])?
        }
        HirType::Managed(ManagedType::Map(..) | ManagedType::Set(_)) => {
            builder.inspect_collection(frame, values[0], &walk.shape)?
        }
        _ => builder.inspect_object(frame, values[0])?,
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
