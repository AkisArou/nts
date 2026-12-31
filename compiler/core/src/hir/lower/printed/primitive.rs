//! Erased adapters for descriptor-based `OrdinaryToPrimitive`.

use super::super::primitive_wrapper::Wrapper;
use super::super::{
    CONVERSION_HOOK, Copy, FuncBuilder, LayoutCollector, Lowered, LoweringSnapshot, Shared,
};
use super::edges::{ClassTarget, Target};
use super::{Body, Facts, Hierarchy, Naming};
use crate::hir::{
    Absent, BinOp, Block, BlockId, Callee, ClassTest, Func, HirType, Layout, ManagedType, OpKind,
    Origin, Param, ParamShape, PrimitiveMethods, Printed, Program, Terminator, ValueId,
};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{NodeId, SemanticSnapshot, TypeId};
use std::collections::{BTreeMap, BTreeSet};

fn closure_slot(hierarchy: &Hierarchy) -> Option<u32> {
    if hierarchy.closures_carry {
        hierarchy.raising_call_slot
    } else {
        // Guarded conversions that could reach a stored hook refuse before
        // this adapter is used. Ordinary conversions can invoke this entry.
        hierarchy.erased_call_slot
    }
}

/// A hook with parameters or a getter needs the ordinary lowering owners:
/// omitted defaults run in the selected method's scope, and invoking a
/// getter's answer uses the uniform closure entry. Collect these bodies
/// before draining the closure worklist, since a default can create a closure.
pub(in crate::hir::lower) fn lower_declared_adapters(
    snapshot: &LoweringSnapshot<'_>,
    foreign: &crate::hir::runtime::ForeignTable,
    shared: &Shared,
    lowered: &mut Lowered,
    collection: &mut LayoutCollector,
    wanted: &mut BTreeSet<usize>,
) {
    let mut plans: BTreeMap<_, _> = shared
        .naming
        .value_of
        .targets
        .iter()
        .chain(&shared.naming.printers.targets)
        .map(|target| {
            (
                target.entry_name(shared.naming.throwing.contains(&target.symbol)),
                target,
            )
        })
        .collect();
    if plans.is_empty() {
        return;
    }
    let extended: Vec<_> = lowered
        .program
        .funcs
        .iter()
        .filter_map(|func| {
            let target = plans.remove(&func.name)?;
            let recv = func.params.first()?;
            (func.frame.is_none()
                && matches!(recv.ty, HirType::Managed(ManagedType::Object(_)))
                && (target.getter || func.params.len() != 1))
                .then(|| {
                    (
                        target,
                        func.name.clone(),
                        recv.clone(),
                        (func.return_type.clone(), func.result_absent, func.raises),
                    )
                })
        })
        .collect();
    for (target, name, param, result) in extended {
        let mut builder = shared.builder(snapshot, foreign, Copy::default());
        if let Ok(func) = lower_hook(&mut builder, target, &name, param, result) {
            lowered.program.funcs.push(func);
            builder.harvest(wanted, &mut lowered.arrivals);
            collection.collect(&mut lowered.program, builder.layouts.into_layouts());
        }
    }
}

fn lower_hook(
    builder: &mut FuncBuilder<'_>,
    target: &Target,
    name: &str,
    param: Param,
    (returns, absent, raises): (HirType, Absent, bool),
) -> Result<Func, Diagnostic> {
    let at = target.declaration;
    let origin = builder.origin(at);
    builder.returns = HirType::Erased;
    builder.raises = true;
    let receiver = builder.push(OpKind::Param(0), param.ty.clone(), origin.clone());
    let mut args = vec![receiver];
    if !target.getter {
        args.extend(builder.lower_implicit_arguments(at, at, receiver)?);
    }
    let body = builder.push(
        OpKind::Call {
            callee: Callee::Direct(name.to_owned()),
            args,
            frame: None,
        },
        returns.clone(),
        origin.clone(),
    );
    let answer = if target.getter {
        if raises {
            builder.emit_the_raise_test(&origin);
        }
        call_getter_answer(builder, at, receiver, body, &returns, &origin)?
    } else {
        match returns {
            HirType::Erased => body,
            HirType::Void | HirType::Never => {
                builder.push(OpKind::ConstUndefined, HirType::Erased, origin.clone())
            }
            _ => builder.erased(body, absent, &origin),
        }
    };
    builder.terminate(Terminator::Return(Some(answer)));
    Ok(builder.finish(
        format!("{name}{CONVERSION_HOOK}"),
        vec![param],
        HirType::Erased,
        origin,
        false,
    ))
}

fn call_getter_answer(
    builder: &mut FuncBuilder<'_>,
    site: NodeId,
    receiver: ValueId,
    answer: ValueId,
    ty: &HirType,
    origin: &Origin,
) -> Result<ValueId, Diagnostic> {
    let callable = matches!(ty, HirType::Managed(ManagedType::Object(held))
        if crate::hir::is_closure_type(*held)
            || super::super::signature_key(builder.snapshot, *held).is_some());
    let this = builder.erased(receiver, Absent::Impossible, origin);
    if !callable {
        return if *ty == HirType::Erased {
            Err(builder.unsupported(
                site,
                "a primitive-conversion getter returning an erased value",
            ))
        } else {
            Ok(this)
        };
    }
    let slot = closure_slot(builder.hierarchy).ok_or_else(|| {
        builder.unsupported(
            site,
            "a primitive-conversion getter without a callable entry",
        )
    })?;
    let null = builder.push(OpKind::ConstNull, ty.clone(), origin.clone());
    let absent = builder.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: answer,
            rhs: null,
        },
        HirType::Bool,
        origin.clone(),
    );
    let skip = builder.new_block();
    let call = builder.new_block();
    builder.branch_empty(absent, skip, call);
    builder.switch_to(skip);
    builder.terminate(Terminator::Return(Some(this)));
    builder.switch_to(call);
    builder.call_a_closure_entry(
        site,
        super::super::ClosureEntry(slot),
        Some(this),
        vec![answer],
        &HirType::Erased,
    )
}

pub(in crate::hir::lower) fn decide(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    naming: &Naming,
    program: &mut Program,
) {
    let erased_hook = ErasedHook::declare(hierarchy, program);
    let functions: BTreeMap<_, _> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    let mut adapters = BTreeMap::new();
    let mut descriptors = BTreeMap::new();
    let mut printed = Vec::new();
    let identities = crate::hir::ClassLayouts::new(program);
    for layout in &program.layouts {
        if let Some((ty, wrapper)) = layout
            .types
            .iter()
            .find_map(|&ty| Wrapper::of(ty).map(|wrapper| (ty, wrapper)))
        {
            let (methods, string) = declare_wrapper(layout, ty, wrapper, &mut adapters);
            printed.push((layout.name.clone(), string));
            descriptors.insert((layout.name.clone(), None), methods);
            continue;
        }
        let mut insert = |class, types: &[TypeId]| {
            let unsupported = types.iter().copied().find(|ty| {
                snapshot.types.get(ty.0 as usize).is_some_and(|ty| {
                    let nts_semantic_schema::TypeKind::Object { properties } = &ty.kind else {
                        return false;
                    };
                    properties.iter().any(|property| {
                        snapshot.key_is_well_known(
                            &property.name,
                            nts_semantic_schema::WellKnownSymbol::ToPrimitive,
                        )
                    })
                })
            });
            let methods = if let Some(ty) = unsupported {
                let name = format!("{}@unavailablePrimitive{}", layout.name, ty.0);
                adapters.entry(name.clone()).or_insert_with(|| {
                    refused_hook(
                        ty,
                        &name,
                        "a conversion through `Symbol.toPrimitive` (see #585)",
                    )
                });
                PrimitiveMethods {
                    value_of: Some(name.clone()),
                    to_string: Some(name),
                }
            } else {
                let mut select = |plan: &super::Plan, string| {
                    if let Some(name) =
                        setter_placeholder(plan, types, layout, string, &mut adapters)
                    {
                        return Some(name);
                    }
                    let (name, getter) = agreed(types, naming, plan, string, &functions)?;
                    Some(ensure_adapter(
                        types[0],
                        &name,
                        getter,
                        &functions,
                        &mut adapters,
                    ))
                };
                let methods = PrimitiveMethods {
                    value_of: select(&naming.value_of, false),
                    to_string: select(&naming.printers, true),
                };
                if let Some(&ty) = types.first() {
                    with_stored_hooks(
                        snapshot,
                        hierarchy,
                        layout,
                        ty,
                        methods,
                        erased_hook.as_ref(),
                        &mut adapters,
                    )
                } else {
                    methods
                }
            };
            if methods.entries().next().is_some() {
                descriptors.insert((layout.name.clone(), class), methods);
            }
        };
        insert(None, &program.base_descriptor_types(layout));
        for class in identities.at(layout).distinct().iter().copied() {
            let types: Vec<_> = layout
                .types
                .iter()
                .copied()
                .filter(|ty| class.types.contains(ty))
                .collect();
            insert(Some(class.symbol), &types);
        }
    }
    program.funcs.extend(adapters.into_values());
    program.primitive_descriptors = descriptors;
    program.printed.extend(printed);
}

fn declare_wrapper(
    layout: &Layout,
    ty: TypeId,
    wrapper: Wrapper,
    adapters: &mut BTreeMap<String, Func>,
) -> (PrimitiveMethods, Printed) {
    let value = wrapper_method(layout, ty, wrapper, false);
    let string = wrapper_method(layout, ty, wrapper, true);
    let value_of = format!("{}{CONVERSION_HOOK}", value.name);
    let printed = Printed::By(string.name.clone());
    adapters.insert(value_of.clone(), adapter(&value, &value_of));
    adapters.insert(value.name.clone(), value);
    adapters.insert(string.name.clone(), string);
    (
        PrimitiveMethods {
            value_of: Some(value_of),
            to_string: None,
        },
        printed,
    )
}

fn setter_placeholder(
    plan: &super::Plan,
    types: &[TypeId],
    layout: &Layout,
    string: bool,
    adapters: &mut BTreeMap<String, Func>,
) -> Option<String> {
    let (&ty, _) = types.split_first()?;
    if !types
        .iter()
        .all(|&ty| matches!(plan.class_target(ty), ClassTarget::SetterOnly))
    {
        return None;
    }
    let name = format!("{}@setterOnly{}_{}", layout.name, u8::from(string), ty.0);
    adapters
        .entry(name.clone())
        .or_insert_with(|| skipped_hook(ty, &name));
    Some(name)
}

fn agreed(
    types: &[TypeId],
    naming: &Naming,
    plan: &super::Plan,
    ordinary_string: bool,
    functions: &BTreeMap<&str, &Func>,
) -> Option<(String, bool)> {
    let mut names = types.iter().map(|&ty| {
        let ClassTarget::Method(target) = plan.class_target(ty) else {
            return None;
        };
        let name = target.entry_name(naming.throwing.contains(&target.symbol));
        if ordinary_string
            && !target.getter
            && functions.get(name.as_str()).is_none_or(|func| {
                func.params.len() == 1
                    && func.return_type == HirType::Managed(ManagedType::String)
                    && func.result_absent == Absent::Impossible
            })
        {
            return None;
        }
        Some((name, target.getter))
    });
    let selected = names.next()??;
    // A structural layout can have several unrelated semantic identities.
    // The per-class descriptors below select each implementation separately.
    let agreed = names.all(|name| name.as_ref() == Some(&selected));
    agreed.then_some(selected)
}

fn ensure_adapter(
    ty: TypeId,
    name: &str,
    getter: bool,
    functions: &BTreeMap<&str, &Func>,
    adapters: &mut BTreeMap<String, Func>,
) -> String {
    let entry = format!("{name}{CONVERSION_HOOK}");
    if functions.contains_key(entry.as_str()) {
        return entry;
    }
    adapters.entry(entry.clone()).or_insert_with(|| {
        let ordinary = functions.get(name).filter(|func| {
            !getter
                && func.params.len() == 1
                && func.frame.is_none()
                && matches!(func.params[0].ty, HirType::Managed(ManagedType::Object(_)))
        });
        ordinary.map_or_else(
            || {
                refused_hook(
                    ty,
                    &entry,
                    "an ordinary conversion through a hook whose callable entry is unavailable",
                )
            },
            |func| adapter(func, &entry),
        )
    });
    entry
}

fn adapter(target: &Func, name: &str) -> Func {
    let mut body = Body::new();
    let receiver = body.push(OpKind::Param(0), target.params[0].ty.clone());
    let result = body.push(
        OpKind::Call {
            callee: Callee::Direct(target.name.clone()),
            args: vec![receiver],
            frame: None,
        },
        target.return_type.clone(),
    );
    let answer = match target.return_type {
        HirType::Erased => result,
        HirType::Void | HirType::Never => body.push(OpKind::ConstUndefined, HirType::Erased),
        _ => body.push(
            OpKind::Erase {
                value: result,
                absent: target.result_absent,
                slots: Absent::Impossible,
            },
            HirType::Erased,
        ),
    };
    function(
        body,
        (receiver, answer),
        target.params.clone(),
        name,
        HirType::Erased,
        target.raises,
    )
}

fn with_stored_hooks(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    layout: &Layout,
    ty: TypeId,
    mut methods: PrimitiveMethods,
    erased_hook: Option<&ErasedHook>,
    adapters: &mut BTreeMap<String, Func>,
) -> PrimitiveMethods {
    for (member, entry) in [
        ("valueOf", &mut methods.value_of),
        ("toString", &mut methods.to_string),
    ] {
        let Some((index, field)) = layout
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name.is_name(member))
        else {
            continue;
        };
        let slot = match field.ty {
            HirType::Managed(ManagedType::Object(held))
                if crate::hir::is_closure_type(held)
                    || super::super::signature_key(snapshot, held).is_some() =>
            {
                closure_slot(hierarchy)
            }
            _ => None,
        };
        let name = format!("{}@storedPrimitive{member}", layout.name);
        let index = u32::try_from(index).expect("HIR field index");
        let body = if let Some(slot) = slot {
            stored_hook(
                ty,
                &name,
                (index, &field.ty),
                (slot, hierarchy.erased_call_arity),
            )
        } else if field.ty == HirType::Erased {
            if let Some(callable) = erased_hook {
                callable.adapter(ty, index, &name)
            } else {
                skipped_hook(ty, &name)
            }
        } else {
            skipped_hook(ty, &name)
        };
        adapters.entry(name.clone()).or_insert(body);
        *entry = Some(name);
    }
    methods
}

/// All callable values with a compiled uniform entry share its ABI.
struct ErasedHook {
    slot: u32,
    arity: usize,
    classes: Vec<TypeId>,
    error: TypeId,
}

impl ErasedHook {
    fn declare(hierarchy: &Hierarchy, program: &mut Program) -> Option<Self> {
        if !program.layouts.iter().any(|layout| {
            layout.fields.iter().any(|field| {
                field.ty == HirType::Erased
                    && (field.name.is_name("toString") || field.name.is_name("valueOf"))
            })
        }) {
            return None;
        }
        let error = crate::hir::provided_error_type(crate::hir::builtin::error_index("TypeError")?);
        program.layout(error)?;
        let slot = closure_slot(hierarchy)?;
        let mut classes = Vec::new();
        for layout in &program.layouts {
            if layout.methods.contains_key(&slot)
                && layout
                    .types
                    .iter()
                    .any(|ty| crate::hir::has_a_closure_body(*ty))
            {
                classes.extend(
                    layout
                        .types
                        .iter()
                        .copied()
                        .filter(|ty| crate::hir::has_a_closure_body(*ty)),
                );
            }
        }
        classes.sort_unstable();
        classes.dedup();
        if classes.is_empty() {
            return None;
        }
        let ty = TypeId(crate::hir::ERASED_HOOK_SIGNATURE);
        let layout = "Fn__ErasedPrimitiveHook";
        let raises = hierarchy.raising_call_slot == Some(slot);
        let suffix = if raises {
            super::super::RAISING_SUFFIX
        } else {
            ""
        };
        let name = format!("{layout}#erased_call{suffix}");
        let declaration = super::super::signature_entries::uniform_declaration(
            name.clone(),
            &receiver_param(&Body::new(), ty),
            hierarchy.erased_call_arity,
            raises,
        )?;
        program.funcs.push(declaration);
        program.layouts.push(Layout {
            types: vec![ty],
            name: layout.to_owned(),
            fields: Vec::new(),
            interfaces: Vec::new(),
            methods: BTreeMap::from([(slot, name)]),
            base: None,
        });
        Some(Self {
            slot,
            arity: hierarchy.erased_call_arity,
            classes,
            error,
        })
    }

    fn adapter(&self, ty: TypeId, field: u32, name: &str) -> Func {
        let mut body = Body::new();
        let param = receiver_param(&body, ty);
        let receiver = body.push(OpKind::Param(0), param.ty.clone());
        let this = erase_receiver(&mut body, receiver);
        let value = body.push(
            OpKind::FieldGet {
                object: receiver,
                field,
            },
            HirType::Erased,
        );
        let i32 = HirType::Int {
            bits: 32,
            signed: true,
        };
        let tag = body.push(OpKind::TagOf { value }, i32.clone());
        let tag_function = body.push(
            OpKind::ConstInt(i128::from(crate::hir::tags::FUNCTION)),
            i32,
        );
        let callable = body.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: tag_function,
            },
            HirType::Bool,
        );
        let compiled = body.push(
            OpKind::InstanceOf {
                value,
                classes: self.classes.clone(),
                test: ClassTest::Layout,
            },
            HirType::Bool,
        );
        let closure = body.push(
            OpKind::unerase(value),
            HirType::Managed(ManagedType::Object(TypeId(
                crate::hir::ERASED_HOOK_SIGNATURE,
            ))),
        );
        let mut args = vec![closure, this];
        if self.arity != 0 {
            let missing = body.push(OpKind::ConstUndefined, HirType::Erased);
            args.resize(self.arity + crate::hir::UNIFORM_ARGUMENTS, missing);
        }
        let result = body.push(
            OpKind::Call {
                callee: Callee::Closure { slot: self.slot },
                args,
                frame: None,
            },
            HirType::Erased,
        );
        let (failure, raised) = self.raise_unavailable(&mut body);
        let mut adapter = function(
            body,
            (receiver, raised),
            vec![param],
            name,
            HirType::Erased,
            true,
        );
        adapter.blocks = vec![
            Block {
                params: Vec::new(),
                ops: super::span(receiver, callable),
                terminator: Terminator::Branch {
                    cond: callable,
                    then_target: BlockId(1),
                    then_args: Vec::new(),
                    else_target: BlockId(2),
                    else_args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: vec![compiled],
                terminator: Terminator::Branch {
                    cond: compiled,
                    then_target: BlockId(3),
                    then_args: Vec::new(),
                    else_target: BlockId(4),
                    else_args: Vec::new(),
                },
            },
            returning(Vec::new(), this),
            returning(super::span(closure, result), result),
            returning(super::span(failure, raised), this),
        ];
        adapter
    }

    fn raise_unavailable(&self, body: &mut Body) -> (ValueId, ValueId) {
        let string = HirType::Managed(ManagedType::String);
        let message = body.push(
            OpKind::ConstString("The primitive conversion hook cannot be called".into()),
            string.clone(),
        );
        let name = body.push(OpKind::ConstString("TypeError".into()), string);
        let error = body.push(
            super::super::property_presence::object_allocation(),
            HirType::Managed(ManagedType::Object(self.error)),
        );
        for (field, value) in [(0, message), (1, name)] {
            body.push(
                OpKind::FieldSet {
                    object: error,
                    field,
                    value,
                },
                HirType::Void,
            );
        }
        let erased = erase_receiver(body, error);
        let raised = body.push(
            OpKind::Call {
                callee: Callee::External("nts_raise".into()),
                args: vec![erased],
                frame: None,
            },
            HirType::Void,
        );
        (message, raised)
    }
}

fn returning(ops: Vec<ValueId>, value: ValueId) -> Block {
    Block {
        params: Vec::new(),
        ops,
        terminator: Terminator::Return(Some(value)),
    }
}

fn receiver_param(body: &Body, ty: TypeId) -> Param {
    Param {
        name: "this".to_owned(),
        shape: ParamShape::Ordinary,
        ty: HirType::Managed(ManagedType::Object(ty)),
        origin: body.origin.clone(),
        known: Facts::TOP,
        written: None,
    }
}

fn erase_receiver(body: &mut Body, value: ValueId) -> ValueId {
    body.push(
        OpKind::Erase {
            value,
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        },
        HirType::Erased,
    )
}

fn skipped_hook(ty: TypeId, name: &str) -> Func {
    let mut body = Body::new();
    let param = receiver_param(&body, ty);
    let this = body.push(OpKind::Param(0), param.ty.clone());
    let erased = erase_receiver(&mut body, this);
    function(
        body,
        (this, erased),
        vec![param],
        name,
        HirType::Erased,
        false,
    )
}

fn stored_hook(
    ty: TypeId,
    name: &str,
    (field, stored): (u32, &HirType),
    (slot, arity): (u32, usize),
) -> Func {
    let mut body = Body::new();
    let param = receiver_param(&body, ty);
    let this = body.push(OpKind::Param(0), param.ty.clone());
    let closure = body.push(
        OpKind::FieldGet {
            object: this,
            field,
        },
        stored.clone(),
    );
    let null = body.push(OpKind::ConstNull, stored.clone());
    let absent = body.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: closure,
            rhs: null,
        },
        HirType::Bool,
    );
    let receiver = erase_receiver(&mut body, this);
    let mut args = vec![closure, receiver];
    if arity != 0 {
        let missing = body.push(OpKind::ConstUndefined, HirType::Erased);
        args.resize(arity + crate::hir::UNIFORM_ARGUMENTS, missing);
    }
    let result = body.push(
        OpKind::Call {
            callee: Callee::Closure { slot },
            args,
            frame: None,
        },
        HirType::Erased,
    );
    let mut func = function(
        body,
        (this, result),
        vec![param],
        name,
        HirType::Erased,
        true,
    );
    let after_receiver = ValueId(receiver.0 + 1);
    func.blocks = vec![
        Block {
            params: Vec::new(),
            ops: super::span(this, receiver),
            terminator: Terminator::Branch {
                cond: absent,
                then_target: BlockId(1),
                then_args: Vec::new(),
                else_target: BlockId(2),
                else_args: Vec::new(),
            },
        },
        Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Return(Some(receiver)),
        },
        Block {
            params: Vec::new(),
            ops: super::span(after_receiver, result),
            terminator: Terminator::Return(Some(result)),
        },
    ];
    func
}

fn refused_hook(ty: TypeId, name: &str, message: &str) -> Func {
    let mut body = Body::new();
    let this = HirType::Managed(ManagedType::Object(ty));
    let receiver = body.push(OpKind::Param(0), this.clone());
    let reason = body.push(
        OpKind::ConstString(message.into()),
        HirType::Managed(ManagedType::String),
    );
    let answer = body.push(
        OpKind::Call {
            callee: Callee::External("nts_refused".to_owned()),
            args: vec![reason],
            frame: None,
        },
        HirType::Void,
    );
    let params = vec![Param {
        name: "this".to_owned(),
        shape: ParamShape::Ordinary,
        ty: this,
        origin: body.origin.clone(),
        known: Facts::TOP,
        written: None,
    }];
    let mut func = function(
        body,
        (receiver, answer),
        params,
        name,
        HirType::Erased,
        false,
    );
    func.blocks[0].terminator = Terminator::Unreachable;
    func
}

fn wrapper_method(layout: &Layout, ty: TypeId, wrapper: Wrapper, string: bool) -> Func {
    let mut body = Body::new();
    let this = HirType::Managed(ManagedType::Object(ty));
    let receiver = body.push(OpKind::Param(0), this.clone());
    let payload = wrapper.payload();
    let value = body.push(
        OpKind::FieldGet {
            object: receiver,
            field: 0,
        },
        payload.clone(),
    );
    let mut result = payload;
    let answer = match wrapper.formatter().filter(|_| string) {
        Some(helper) => {
            result = HirType::Managed(ManagedType::String);
            body.push(
                OpKind::Call {
                    callee: Callee::External(helper.to_owned()),
                    args: vec![value],
                    frame: None,
                },
                result.clone(),
            )
        }
        None => value,
    };
    let params = vec![Param {
        name: "this".to_owned(),
        shape: ParamShape::Ordinary,
        ty: this,
        origin: body.origin.clone(),
        known: Facts::TOP,
        written: None,
    }];
    let member = if string { "toString" } else { "valueOf" };
    let name = format!("{}@{member}", layout.name);
    function(body, (receiver, answer), params, &name, result, false)
}

fn function(
    body: Body,
    (receiver, answer): (ValueId, ValueId),
    params: Vec<Param>,
    name: &str,
    return_type: HirType,
    raises: bool,
) -> Func {
    Func {
        name: name.to_owned(),
        params,
        return_type,
        blocks: vec![Block {
            params: Vec::new(),
            ops: super::span(receiver, answer),
            terminator: Terminator::Return(Some(answer)),
        }],
        values: body.values,
        origin: body.origin,
        exported: false,
        raises,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
        written_return: None,
        result_absent: Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    }
}
