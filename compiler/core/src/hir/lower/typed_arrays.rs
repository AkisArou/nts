//! Choose typed-array shapes and lower their construction, copying, and methods.

use crate::hir::builtin::ElementKind;

use super::{
    ArrayFill, BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, MemberKey, NodeId,
    NumericBuiltin, OpKind, Origin, SemanticSnapshot, Terminator, TypeId, TypeKind, UnOp, ValueId,
    provided, syntax, type_bases,
};

/// [`representation`](super::representation), refusing a type that contains itself.
///
/// # Why a type can do that at all
///
/// `class Node { next: Node }` is fine and common, and it terminates here
/// because an object's representation is a *pointer* — the arm returns without
/// looking at the fields. `type Tree = Tree[]` does not: an array's
/// representation names its element type, and the element is the array. There
/// is no finite `HirType` for it, so building one recurses until the stack ends.
///
/// # Why refusing is the answer for now and not forever
///
/// The runtime is already more relaxed than this: an array of references uses
/// one descriptor for all of them, because *every* reference is a pointer and
/// the descriptor describes the element's shape rather than what it points at.
/// So a representation exists; what is missing is a way to *spell* it, which
/// means a recursion marker in `HirType` and every pass agreeing about what it
/// means. That is a type-system change and is refused rather than guessed at.
///
/// The list is a path rather than a set: two sibling fields of the same array
/// type are not a cycle, and treating them as one would refuse ordinary code.
/// The element type of a typed array this type descends from.
///
/// By the same walk `provided_error_base` uses, and for the same reason: the
/// checker's property list is flattened, so nothing in it says a member came
/// from a base whose storage this compiler models itself.
pub(super) fn inherited_typed_array(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
) -> Option<ElementKind> {
    type_bases::walk(snapshot, ty, type_bases::Order::Reversed)
        .filter_map(|base| provided(snapshot, base))
        .find_map(crate::hir::builtin::typed_array_kind)
}

/// Whether a type declares storage of its own.
///
/// Neither a method nor an accessor is a field, and `MemberKind` says which is
/// which. It used to be asked of the *type* -- "a property whose type is a
/// function" -- which cannot tell a method from a field holding a closure.
/// `own` is what separates what the class wrote from what the flattened list
/// inherited.
pub(super) fn declares_storage(properties: &[nts_semantic_schema::PropertyRecord]) -> bool {
    properties
        .iter()
        .any(|property| property.own && property.kind.is_stored())
}

/// The one type a `Property<T>` intersection holds beside its brand -- an
/// object whose properties are the optional `__c_property`, and
/// `__c_required` for a `RequiredProperty<T>` -- or `None` for any other
/// intersection.
pub(super) fn property_branded(snapshot: &SemanticSnapshot, parts: &[TypeId]) -> Option<TypeId> {
    let brand = |id: &TypeId| {
        matches!(snapshot.types.get(id.0 as usize).map(|record| &record.kind), Some(TypeKind::Object { properties })
            if properties.iter().any(|p| p.name.is_name("__c_property"))
                && properties.iter().all(|p| matches!(p.name.public_name(), Some("__c_property" | "__c_required")) && p.optional && p.readonly))
    };
    let [a, b] = parts else { return None };
    match (brand(a), brand(b)) {
        (true, false) => Some(*b),
        (false, true) => Some(*a),
        _ => None,
    }
}

/// What a typed array class stores: its element's width in bytes, the
/// runtime's tag for that element, and the view type. Derived once, by
/// `typed_array_shape`, and handed whole to each way of making the view.
struct ViewShape {
    width: f64,
    kind: ElementKind,
    ty: HirType,
}

fn view_constructor(kind: ElementKind) -> &'static str {
    if kind.is_bigint() {
        "nts_bigint_view_new"
    } else {
        "nts_view_new"
    }
}

pub(super) fn typed_view_element(ty: &HirType) -> Option<&HirType> {
    match ty {
        HirType::Managed(ManagedType::View(kind)) => Some(kind.value_type()),
        _ => None,
    }
}

impl FuncBuilder<'_> {
    /// `new Uint8Array(n)`, and the buffer underneath it.
    ///
    /// Two allocations because there are two objects: the specification's
    /// constructor makes an `ArrayBuffer` of `n * width` bytes and returns a
    /// view over the whole of it. That was invisible while a typed array owned
    /// its elements inline, and it is the observable difference now -- `.buffer`
    /// answers, and two views over one buffer alias.
    ///
    /// The length is `ToIndex` and the *byte* length is what the buffer needs,
    /// so the guard is on the element count and the multiplication happens
    /// after it. Guarding the product instead would refuse a count the language
    /// allows on a width the language allows.
    /// A typed array class's storage width, tag and representation.
    ///
    /// One derivation, asked by the constructor and by the `of`/`from`
    /// factories -- which build the same object and would otherwise each decide
    /// what a `Uint8Array` is.
    fn typed_array_shape(kind: ElementKind) -> ViewShape {
        ViewShape {
            width: f64::from(kind.width()),
            kind,
            ty: HirType::Managed(ManagedType::View(kind)),
        }
    }

    /// `Uint8Array.from(xs)` -- the constructor's array case, under its other
    /// name.
    ///
    /// Routed to the same code rather than reimplemented: `from` with one array
    /// argument *is* `new Uint8Array(xs)`, and the specification's second
    /// argument -- a mapping function -- is refused by name rather than
    /// ignored, which would silently drop it.
    pub(super) fn lower_typed_array_from(
        &mut self,
        id: NodeId,
        class: &str,
        element: ElementKind,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let [source] = arguments else {
            return Err(self.unsupported(
                id,
                &format!("a `{class}.from` with a mapping function or with no argument"),
            ));
        };
        let shape = Self::typed_array_shape(element);
        if let Some(view) = self.view_from_bigint_literal(id, *source, &shape, None)? {
            return Ok(view);
        }
        let wanted = HirType::Managed(ManagedType::Array(Box::new(element.content_type().clone())));
        let values = if self.kind_of(*source) == Some(syntax::ARRAY_LITERAL_EXPRESSION) {
            self.lower_expecting(*source, &wanted)?
        } else {
            self.lower_expression(*source)?
        };
        if !matches!(
            self.values[values.0 as usize].ty,
            HirType::Managed(ManagedType::Array(_))
        ) {
            return Err(self.unsupported(
                id,
                &format!(
                    "a `{class}.from` over something that is not an array, which needs the \
                     iteration protocol"
                ),
            ));
        }
        self.view_copied_from_array(id, values, &shape, None)
    }

    /// `Uint8Array.of(1, 2, 3)` -- the arguments, as an array, then the same.
    ///
    /// The array is built here rather than asked for: `of` takes its elements
    /// as arguments, so there is no node to lower as one. Its length is the
    /// argument count, which is why the stores are unchecked -- `ArrayNew` made
    /// exactly those slots a line earlier.
    pub(super) fn lower_typed_array_of(
        &mut self,
        id: NodeId,
        class: &str,
        element: ElementKind,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let bigint = element.is_bigint();
        let content = element.content_type();
        let shape = Self::typed_array_shape(element);
        let arguments_values =
            self.builtin_arguments(id, NumericBuiltin::TypedOf { bigint }, arguments)?;
        let origin = self.origin(id);
        // `f64::from(u32)` rather than `as`: an argument list longer than a
        // `u32` is not a program, and the cast clippy objects to would round
        // one silently rather than say so.
        let Ok(arity) = u32::try_from(arguments.len()) else {
            return Err(self.unsupported(id, &format!("a `{class}.of` with that many arguments")));
        };
        let count = self.push(
            OpKind::ConstFloat(f64::from(arity)),
            HirType::NUMBER,
            origin.clone(),
        );
        if bigint {
            let items = arguments
                .iter()
                .zip(arguments_values)
                .map(|(&argument, value)| self.coerce(value, content, argument))
                .collect::<Result<Vec<_>, _>>()?;
            return self.view_from_bigint_items(id, &shape, None, count, items);
        }
        let values = self.push(
            OpKind::ArrayNew {
                length: count,
                fill: ArrayFill::Uninitialized,
                region: None,
            },
            HirType::Managed(ManagedType::Array(Box::new(content.clone()))),
            origin.clone(),
        );
        for (at, (argument, value)) in arguments.iter().zip(arguments_values).enumerate() {
            let value = self.coerce(value, content, *argument)?;
            let index = self.push(
                OpKind::ConstFloat(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
                HirType::NUMBER,
                origin.clone(),
            );
            self.push(
                OpKind::ArraySet {
                    array: values,
                    index,
                    value,
                    checked: false,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        self.view_copied_from_array(id, values, &shape, None)
    }

    pub(super) fn lower_new_typed_array(
        &mut self,
        id: NodeId,
        class: &str,
        element: ElementKind,
    ) -> Result<ValueId, Diagnostic> {
        // Before any argument is lowered: a typed array built among them is
        // not the class being made.
        let made_as = self.view_made_as.take();
        let shape = Self::typed_array_shape(element);
        let origin = self.origin(id);
        let arguments = self.arguments_of(id);

        let Some(first) = arguments.first() else {
            // `new Uint8Array()` is an empty one, which is a buffer of no
            // bytes rather than a refusal.
            let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            return self.view_over_fresh_buffer(id, zero, zero, &shape, made_as);
        };
        if arguments.len() == 1
            && let Some(view) = self.view_from_bigint_literal(id, *first, &shape, made_as)?
        {
            return Ok(view);
        }
        // **An array literal is lowered at the view's element type.** `new
        // Uint8Array([])` types its literal `never[]` and falls back to the
        // *contextual* type, which is the constructor's `ArrayLike<number> |
        // Iterable<number>` -- not an array, so the literal refused for the
        // shape it was about to be given. Asked of the node rather than of the
        // lowered value, because the value is what the expectation decides.
        let count = if self.kind_of(*first) == Some(syntax::ARRAY_LITERAL_EXPRESSION) {
            let wanted =
                HirType::Managed(ManagedType::Array(Box::new(element.content_type().clone())));
            self.lower_expecting(*first, &wanted)?
        } else {
            self.lower_expression(*first)?
        };
        // `new Uint8Array(buffer, offset, length)` is a *window* onto storage
        // that already exists, which is the whole reason a view is a distinct
        // representation: it is how two of them come to name the same bytes.
        if matches!(
            self.values[count.0 as usize].ty,
            HirType::Managed(ManagedType::Buffer)
        ) {
            return self.lower_view_over(id, class, count, &arguments[1..], &shape, made_as);
        }
        // `new Uint8Array([1, 2, 3])` **copies from** what it is given rather
        // than sizing to it, which is the one case below. Anything else is
        // refused by name rather than read as a length, which would allocate
        // whatever the pointer happened to be.
        if let HirType::Managed(ManagedType::Array(_)) = self.values[count.0 as usize].ty.clone() {
            return self.view_copied_from_array(id, count, &shape, made_as);
        }
        // From another typed array it copies too, each element converted to the
        // kind being made.
        if typed_view_element(&shape.ty).is_some()
            && typed_view_element(&self.values[count.0 as usize].ty).is_some()
        {
            self.require_live_view(
                id,
                count,
                "Cannot perform Construct on a detached or out-of-bounds ArrayBuffer",
            )?;
            let length = self.push(OpKind::Length(count), HirType::NUMBER, origin.clone());
            let view = self.view_of_count(id, length, &shape, made_as)?;
            let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            self.copy_view(id, view, count, zero)?;
            return Ok(view);
        }
        if !matches!(
            self.values[count.0 as usize].ty,
            HirType::Int { .. } | HirType::Float { .. }
        ) {
            return Err(self.unsupported(id, &format!("a `new {class}` from a value")));
        }
        // To a number before the guard and the multiplication. A specialized
        // copy hands this an `i32`, and the guard compares against constants
        // that are doubles: C converts at the comparison and LLVM refuses the
        // IR, so the backend that checks is the one that noticed.
        let count = self.coerce(count, &HirType::NUMBER, id)?;
        self.guard_buffer_length(id, count, "Invalid typed array length")?;
        // `new Uint8Array(3.5)` has three elements. The count is converted here
        // because the bounds analysis reads it as the view's length: 3.5 would
        // put an index of 3 in range.
        let count = self.guarded_index(count, &origin);
        self.view_of_count(id, count, &shape, made_as)
    }

    /// `new Uint8Array(buffer)`, `(buffer, offset)` and `(buffer, offset, length)`.
    ///
    /// A window onto bytes that already exist, and the only way in the language
    /// to make two views name the same storage. Everything the representation
    /// was introduced for is reachable from here.
    ///
    /// Offset alignment, the buffer's length, and the window's extent are
    /// separate checks with separate messages:
    ///
    ///   * an offset that is not a multiple of the element width --
    ///     `start offset of Uint16Array should be a multiple of 2`
    ///   * an incomplete final element in a fixed buffer viewed without an
    ///     explicit length
    ///   * an offset past the end -- `Start offset 20 is outside the bounds`
    ///   * a length that does not fit -- `Invalid typed array length: 20`
    ///
    /// Omitting the length is not the same as passing the remainder: the view
    /// **tracks**, so it follows the buffer through `resize`. That is the
    /// observable difference between `new Uint8Array(buffer)` and
    /// `view.subarray(0)`, and it is why `tracking` is a constructor argument
    /// rather than something the runtime infers from a zero.
    fn lower_view_over(
        &mut self,
        id: NodeId,
        class: &str,
        buffer: ValueId,
        rest: &[NodeId],
        shape: &ViewShape,
        made_as: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let &ViewShape {
            width,
            kind,
            ref ty,
        } = shape;
        let origin = self.origin(id);
        let mut arguments = rest
            .iter()
            .map(|&node| (node, self.builtin_raw_argument(node, true)));
        let offset = arguments
            .next()
            .map(|(node, value)| value.map(|value| (node, value)))
            .transpose()?;
        let length = arguments
            .next()
            .map(|(node, value)| value.map(|value| (node, value)))
            .transpose()?;
        for (_, extra) in arguments {
            extra?;
        }
        let offset = self.view_offset(id, class, offset, width)?;
        let (count, tracking) = self.view_extent(id, class, buffer, offset, length, width)?;
        let kind_value = self.push(
            OpKind::ConstFloat(f64::from(kind)),
            HirType::NUMBER,
            origin.clone(),
        );
        let view = self.call_runtime(
            view_constructor(kind),
            vec![buffer, offset, count, kind_value, tracking],
            ty.clone(),
            &origin,
        );
        self.make_view_an_instance(view, made_as, &origin);
        self.guard_allocated_view(id, view)?;
        Ok(view)
    }

    /// Convert the offset once, then check its alignment before converting the length.
    fn view_offset(
        &mut self,
        id: NodeId,
        class: &str,
        offset: Option<(NodeId, ValueId)>,
        width: f64,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let Some((source, offset)) = offset else {
            return Ok(self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin));
        };
        let offset = self.view_index(
            id,
            source,
            offset,
            "Start offset is outside the bounds of the buffer",
        )?;
        if width > 1.0 {
            let misaligned = self.view_misaligned(offset, width, &origin);
            let message = format!("start offset of {class} should be a multiple of {width}");
            self.refuse_when(id, misaligned, "RangeError", &message)?;
        }
        Ok(offset)
    }

    fn view_index(
        &mut self,
        id: NodeId,
        source: NodeId,
        value: ValueId,
        message: &str,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.convert_builtin_number(
            (id, source),
            value,
            super::numeric_arguments::Undefined::ToNumber,
        )?;
        let value = self.coerce(value, &HirType::NUMBER, id)?;
        self.guard_buffer_length(id, value, message)?;
        Ok(self.guarded_index(value, &self.origin(id)))
    }

    fn view_extent(
        &mut self,
        id: NodeId,
        class: &str,
        buffer: ValueId,
        offset: ValueId,
        length: Option<(NodeId, ValueId)>,
        width: f64,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let origin = self.origin(id);
        let Some((source, value)) = length.filter(|&(source, value)| {
            let op = &self.values[value.0 as usize];
            self.undefined_argument(source).is_none()
                && !matches!(op.kind, OpKind::ConstUndefined)
                && op.ty != HirType::Void
        }) else {
            return self.tracking_view_extent(id, class, buffer, offset, width);
        };
        let Some(undefined) = self.builtin_argument_maybe_undefined(id, source, value)? else {
            return self.fixed_view_extent(id, buffer, offset, (source, value), width);
        };
        let omitted = self.new_block();
        let explicit = self.new_block();
        let done = self.new_block();
        let count = self.push_block_param(done, HirType::NUMBER, origin.clone());
        let tracking = self.push_block_param(done, HirType::Bool, origin);
        self.terminate(Terminator::Branch {
            cond: undefined,
            then_target: omitted,
            then_args: Vec::new(),
            else_target: explicit,
            else_args: Vec::new(),
        });
        self.switch_to(omitted);
        let (remaining, tracks) = self.tracking_view_extent(id, class, buffer, offset, width)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![remaining, tracks],
        });
        self.switch_to(explicit);
        let (window, fixed) = self.fixed_view_extent(id, buffer, offset, (source, value), width)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![window, fixed],
        });
        self.switch_to(done);
        Ok((count, tracking))
    }

    fn tracking_view_extent(
        &mut self,
        id: NodeId,
        class: &str,
        buffer: ValueId,
        offset: ValueId,
        width: f64,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let origin = self.origin(id);
        let byte_length = self.call_runtime(
            "nts_buffer_byte_length",
            vec![buffer],
            HirType::NUMBER,
            &origin,
        );
        if width > 1.0 {
            self.guard_tracking_extent(id, class, buffer, byte_length, width)?;
        }
        self.guard_within(
            id,
            offset,
            byte_length,
            "Start offset is outside the bounds of the buffer",
        )?;
        // The runtime derives a tracking view's count from the buffer.
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let tracks = self.push(OpKind::ConstBool(true), HirType::Bool, origin);
        Ok((zero, tracks))
    }

    /// The window has to fit after its length is converted to an index.
    fn fixed_view_extent(
        &mut self,
        id: NodeId,
        buffer: ValueId,
        offset: ValueId,
        (source, value): (NodeId, ValueId),
        width: f64,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let origin = self.origin(id);
        let count = self.view_index(id, source, value, "Invalid typed array length")?;
        let byte_length = self.call_runtime(
            "nts_buffer_byte_length",
            vec![buffer],
            HirType::NUMBER,
            &origin,
        );
        let width_value = self.push(OpKind::ConstFloat(width), HirType::NUMBER, origin.clone());
        let span = self.push(
            OpKind::Binary {
                op: BinOp::Mul,
                lhs: count,
                rhs: width_value,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let end = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: offset,
                rhs: span,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.guard_within(id, end, byte_length, "Invalid typed array length")?;
        let fixed = self.push(OpKind::ConstBool(false), HirType::Bool, origin);
        Ok((count, fixed))
    }

    /// A fixed buffer must end on an element boundary when length is omitted.
    /// A resizable buffer tracks its length in whole elements, even if it ends
    /// with a partial one. Only inspect the resizable flag on the odd path.
    fn guard_tracking_extent(
        &mut self,
        id: NodeId,
        class: &str,
        buffer: ValueId,
        byte_length: ValueId,
        width: f64,
    ) -> Result<(), Diagnostic> {
        if let OpKind::Call {
            callee: Callee::External(helper),
            args,
            ..
        } = &self.values[buffer.0 as usize].kind
            && (helper == "nts_buffer_new_resizable"
                || (helper == "nts_buffer_new"
                    && args.first().is_some_and(|length| {
                        matches!(self.values[length.0 as usize].kind,
                            OpKind::ConstFloat(bytes) if bytes.trunc() % width == 0.0)
                    })))
        {
            return Ok(());
        }
        let origin = self.origin(id);
        let misaligned = self.view_misaligned(byte_length, width, &origin);
        let inspect = self.new_block();
        let done = self.new_block();
        self.terminate(Terminator::Branch {
            cond: misaligned,
            then_target: inspect,
            then_args: Vec::new(),
            else_target: done,
            else_args: Vec::new(),
        });
        self.switch_to(inspect);
        let resizable =
            self.call_runtime("nts_buffer_resizable", vec![buffer], HirType::Bool, &origin);
        let fixed = self.push(
            OpKind::Unary {
                op: UnOp::Not,
                operand: resizable,
            },
            HirType::Bool,
            origin,
        );
        let message = format!("byte length of {class} should be a multiple of {width}");
        self.refuse_when(id, fixed, "RangeError", &message)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(done);
        Ok(())
    }

    fn view_misaligned(&mut self, extent: ValueId, width: f64, origin: &Origin) -> ValueId {
        let width_value = self.push(OpKind::ConstFloat(width), HirType::NUMBER, origin.clone());
        let remainder = self.push(
            OpKind::Binary {
                op: BinOp::Rem,
                lhs: extent,
                rhs: width_value,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: remainder,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// Refuse when `value` is past `limit`.
    fn guard_within(
        &mut self,
        id: NodeId,
        value: ValueId,
        limit: ValueId,
        message: &str,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let past = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: value,
                rhs: limit,
            },
            HirType::Bool,
            origin,
        );
        self.refuse_when(id, past, "RangeError", message)
    }

    /// A plain literal only supplies this view's initial values. Evaluate
    /// them in source order before allocating the view, then store them in
    /// its own slots without building an intermediate bigint array.
    fn view_from_bigint_literal(
        &mut self,
        id: NodeId,
        source: NodeId,
        shape: &ViewShape,
        made_as: Option<TypeId>,
    ) -> Result<Option<ValueId>, Diagnostic> {
        if !shape.kind.is_bigint() || self.kind_of(source) != Some(syntax::ARRAY_LITERAL_EXPRESSION)
        {
            return Ok(None);
        }
        let nodes = self.children(source);
        if nodes.iter().any(|&node| {
            matches!(
                self.kind_of(node),
                Some(syntax::SPREAD_ELEMENT | syntax::OMITTED_EXPRESSION)
            )
        }) {
            return Ok(None);
        }
        let length = u32::try_from(nodes.len()).map_err(|_| {
            self.unsupported(id, "a bigint view literal with more than 2^32 elements")
        })?;
        let items = nodes
            .into_iter()
            .map(|node| {
                let value = self.lower_expecting(node, &HirType::BigInt)?;
                self.coerce(value, &HirType::BigInt, node)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let count = self.range_number(f64::from(length), &self.origin(id));
        self.view_from_bigint_items(id, shape, made_as, count, items)
            .map(Some)
    }

    fn view_from_bigint_items(
        &mut self,
        id: NodeId,
        shape: &ViewShape,
        made_as: Option<TypeId>,
        count: ValueId,
        items: Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let view = self.view_of_count(id, count, shape, made_as)?;
        let origin = self.origin(id);
        for (index, value) in (0u32..).zip(items) {
            let index = self.range_number(f64::from(index), &origin);
            self.push(
                OpKind::ArraySet {
                    array: view,
                    index,
                    value,
                    checked: false,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        Ok(view)
    }

    /// A buffer of `bytes`, and a view of `count` elements over the whole of it.
    /// `new Uint8Array([1, 2, 3])` -- a view sized to the array, then filled.
    ///
    /// **An array only**, and for the same reason `new Set([…])` takes one: any
    /// other iterable needs `Iterable<T>` to be representable, which is library
    /// interface dispatch. `new Uint8Array(anotherView)` is still refused, by
    /// name; it wants `nts_view_set`, which copies between two *views* and is a
    /// different operation from this one.
    ///
    /// **Nothing new in the runtime.** The fill is `Place::Element` per index,
    /// which is what `a[i] = v` already lowers to on a view -- so the narrowing
    /// each element needs (a `double` into a `uint8`) is the one the assignment
    /// path already decides, in one place, rather than a second rule here that
    /// would agree with it until it did not.
    fn view_copied_from_array(
        &mut self,
        id: NodeId,
        source: ValueId,
        shape: &ViewShape,
        made_as: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(source), HirType::NUMBER, origin);
        let view = self.view_of_count(id, length, shape, made_as)?;
        self.copy_into_view(id, source, length, (view, None))?;
        Ok(view)
    }

    /// A zero-filled typed array of the receiver's builtin kind.
    pub(super) fn fresh_view(
        &mut self,
        id: NodeId,
        view: ValueId,
        count: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let HirType::Managed(ManagedType::View(kind)) = self.values[view.0 as usize].ty else {
            unreachable!("fresh_view requires a typed-array receiver");
        };
        let shape = Self::typed_array_shape(kind);
        self.view_of_count(id, count, &shape, None)
    }

    fn view_of_count(
        &mut self,
        id: NodeId,
        count: ValueId,
        shape: &ViewShape,
        made_as: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let stride = self.push(
            OpKind::ConstFloat(shape.width),
            HirType::NUMBER,
            origin.clone(),
        );
        let bytes = self.push(
            OpKind::Binary {
                op: BinOp::Mul,
                lhs: count,
                rhs: stride,
            },
            HirType::NUMBER,
            origin,
        );
        self.view_over_fresh_buffer(id, bytes, count, shape, made_as)
    }

    fn view_over_fresh_buffer(
        &mut self,
        id: NodeId,
        bytes: ValueId,
        count: ValueId,
        shape: &ViewShape,
        made_as: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let &ViewShape { kind, ref ty, .. } = shape;
        let origin = self.origin(id);
        let buffer = self.call_runtime(
            "nts_buffer_new",
            vec![bytes],
            HirType::Managed(ManagedType::Buffer),
            &origin,
        );
        self.guard_allocated(id, buffer)?;
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let kind_value = self.push(
            OpKind::ConstFloat(f64::from(kind)),
            HirType::NUMBER,
            origin.clone(),
        );
        // Not tracking: a view constructed from a length has that length, and
        // only `new Uint8Array(buffer)` follows the buffer through a resize.
        let tracking = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        let view = self.call_runtime(
            view_constructor(kind),
            vec![buffer, zero, count, kind_value, tracking],
            ty.clone(),
            &origin,
        );
        self.make_view_an_instance(view, made_as, &origin);
        self.guard_allocated_view(id, view)?;
        Ok(view)
    }

    /// Make the view just made an instance of `made_as`, a class extending a
    /// typed array, directly after its making ([`OpKind::ViewOfClass`]).
    fn make_view_an_instance(&mut self, view: ValueId, made_as: Option<TypeId>, origin: &Origin) {
        if let Some(class) = made_as {
            self.push(
                OpKind::ViewOfClass { view, class },
                HirType::Void,
                origin.clone(),
            );
        }
    }

    /// The same null check `guard_allocated` makes, for a view.
    pub(super) fn guard_allocated_view(
        &mut self,
        id: NodeId,
        view: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let ty = self.values[view.0 as usize].ty.clone();
        let null = self.push(OpKind::ConstNull, ty, origin.clone());
        let failed = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: view,
                rhs: null,
            },
            HirType::Bool,
            origin,
        );
        self.refuse_when(id, failed, "RangeError", "Array buffer allocation failed")
    }

    /// A method call on a typed array.
    ///
    /// Resolve a source method through the receiver's declared class or a
    /// proved allocation before lowering the builtin. The view's type gives
    /// the element width. Its class decides which method runs.
    pub(super) fn lower_view_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        receiver_node: NodeId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if let Some(declared) = self.view_member_owner(receiver_node, member) {
            return self.lower_object_method(id, receiver, declared, member, arguments);
        }
        let name = self
            .literal_name(member)
            .unwrap_or_else(|| "a computed name".to_owned());
        if (super::view_methods::element_method(&name) || name == "toString")
            && let Some(key) = self.property_key(member).map(MemberKey::method)
            && let Some(owner) = self.allocated_view_method_owner(id, receiver, &key, &name)?
        {
            return self.lower_object_method(id, receiver, owner, member, arguments);
        }
        self.lower_view_builtin(id, receiver, &name, arguments)
    }

    fn allocated_view_method_owner(
        &self,
        id: NodeId,
        receiver: ValueId,
        key: &MemberKey,
        name: &str,
    ) -> Result<Option<TypeId>, Diagnostic> {
        let receiver_op = &self.values[receiver.0 as usize];
        if !self.hierarchy.declares.iter().any(|(&class, members)| {
            members.contains(key) && self.represent(class).as_ref() == Some(&receiver_op.ty)
        }) {
            return Ok(None);
        }
        // A newly constructed view keeps its source class even when a binding
        // is annotated with the builtin type. Its descriptor was set in HIR.
        if let Some(class) = self.values.iter().rev().find_map(|op| match op.kind {
            OpKind::ViewOfClass { view, class } if view == receiver => Some(class),
            _ => None,
        }) {
            return Ok(self.hierarchy.declaring(class, key).map(|_| class));
        }
        if matches!(&receiver_op.kind, OpKind::Call { callee: Callee::External(helper), .. } if crate::hir::views::is_view_constructor(helper))
        {
            return Ok(None);
        }
        Err(self.unsupported(
            id,
            &format!("a typed array `{name}` call whose receiver may use a source override"),
        ))
    }

    pub(super) fn view_has_byte_member(
        &self,
        id: NodeId,
        view: ValueId,
        kind: ElementKind,
        name: &str,
    ) -> Result<bool, Diagnostic> {
        if kind == ElementKind::Uint8 {
            return Ok(true);
        }
        let key = MemberKey::method(super::PropertyKey::Name(name.to_owned()));
        self.allocated_view_method_owner(id, view, &key, name)
            .map(|owner| owner.is_some())
    }

    pub(super) fn view_member_owner(&self, receiver: NodeId, member: NodeId) -> Option<TypeId> {
        let declared = self.class_behind(*self.snapshot.node_types.get(&receiver)?);
        let key = self.property_key(member)?;
        self.hierarchy
            .declaring(declared, &MemberKey::method(key))
            .map(|_| declared)
    }

    /// One number an argument to a view method supplies, with its default.
    ///
    /// An *optional parameter* is erased here, and `Buffer#subarray(start?,
    /// end?)` forwards both to `super.subarray(start, end)` -- so the argument
    /// arriving at a view method is routinely an erased value rather than a
    /// number. Coercing it refused with "an erased value where a concrete
    /// representation is wanted", which is true and is not the question: an
    /// absent optional means the default.
    ///
    /// Decided in the runtime rather than by a branch here, because a merge
    /// needs a type and `lower_branching_value` takes it from the *node*, which
    /// at this point is the call and not the endpoint.
    pub(super) fn view_number(
        &mut self,
        id: NodeId,
        argument: Option<&NodeId>,
        fallback: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let Some(node) = argument else {
            return Ok(fallback);
        };
        let value = self.lower_expression(*node)?;
        if self.values[value.0 as usize].ty != HirType::Erased {
            return self.coerce(value, &HirType::NUMBER, id);
        }
        let origin = self.origin(id);
        Ok(self.call_runtime(
            "nts_value_number_or",
            vec![value, fallback],
            HirType::NUMBER,
            &origin,
        ))
    }

    /// The typed-array methods themselves, with the receiver already lowered.
    ///
    /// Split from [`Self::lower_view_method`] so that `super.fill(...)` can
    /// reach them. `Buffer extends Uint8Array` and declares no storage of its
    /// own, so `this` inside `Buffer#fill` is already a `view<u8>` -- but the
    /// call went through `lower_super`, which builds the name `Uint8Array#fill`
    /// and looks for a compiled function of that name. There is none, and there
    /// never will be: the method is the runtime's.
    ///
    /// Three of `buffer`'s own methods were stopped that way -- `fill`,
    /// `subarray` and `slice` -- and `subarray` was *already implemented* here.
    /// So the missing piece was never the method; it was that one spelling of
    /// the call could reach this and another could not.
    pub(super) fn lower_view_builtin(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if let Some(answer) = self.lower_view_elements(id, receiver, name, arguments)? {
            return Ok(answer);
        }
        let name = name.to_owned();
        let origin = self.origin(id);
        let ty = self.values[receiver.0 as usize].ty.clone();
        // The relative-index pair, which the runtime clamps the way
        // `nts_array_slice` does -- a negative endpoint counts from the end and
        // is not an error. `to` defaults to the length, read back rather than
        // spelled, because a tracking view's length is not known here.
        let endpoints = |me: &mut Self| -> Result<(ValueId, ValueId), Diagnostic> {
            let zero = me.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            let from = me.view_number(id, arguments.first(), zero)?;
            let to = match arguments.get(1) {
                Some(node) => {
                    let length = me.call_runtime(
                        "nts_view_length",
                        vec![receiver],
                        HirType::NUMBER,
                        &origin,
                    );
                    me.view_number(id, Some(node), length)?
                }
                None => {
                    me.call_runtime("nts_view_length", vec![receiver], HirType::NUMBER, &origin)
                }
            };
            Ok((from, to))
        };
        match name.as_str() {
            // Aliases. Two views over one buffer, which is the property the
            // representation exists for.
            "subarray" => {
                let (from, to) = endpoints(self)?;
                let view =
                    self.call_runtime("nts_view_subarray", vec![receiver, from, to], ty, &origin);
                self.guard_allocated_view(id, view)?;
                Ok(view)
            }
            // Copies, and the difference between this and `subarray` is the
            // case that fails if the two are implemented the same way.
            "slice" => {
                let (from, to) = endpoints(self)?;
                let view =
                    self.call_runtime("nts_view_slice", vec![receiver, from, to], ty, &origin);
                self.guard_allocated_view(id, view)?;
                Ok(view)
            }
            "copyWithin" | "set" => self.lower_view_move(id, receiver, &name, arguments),
            // `fill(value, start, end)`, whose endpoints are arguments *one and
            // two* -- so it cannot use the `endpoints` closure above, which
            // reads zero and one for the methods that take only a range.
            //
            // It is what held `string_decoder`: `StringDecoder#constructor`
            // calls `Buffer.alloc`, `alloc` calls `Buffer#fill`, and that calls
            // this. One missing method, three cascades, and a module with no
            // exports at all.
            //
            // Returns the receiver, as the specification says, so
            // `new Uint8Array(4).fill(0)` is an expression rather than a
            // statement.
            "fill" => {
                let Some(node) = arguments.first() else {
                    return Err(self
                        .unsupported(id, "`fill` on a typed array with no value to fill it with"));
                };
                let value = self.lower_expression(*node)?;
                let kind = self.view_kind(receiver).expect("a typed array receiver");
                let value = self.coerce(value, kind.content_type(), id)?;
                let value = if kind.is_bigint() {
                    self.push(
                        OpKind::Convert(value),
                        HirType::Int {
                            bits: 64,
                            signed: false,
                        },
                        origin.clone(),
                    )
                } else {
                    value
                };
                let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                let from = self.view_number(id, arguments.get(1), zero)?;
                let length =
                    self.call_runtime("nts_view_length", vec![receiver], HirType::NUMBER, &origin);
                let to = self.view_number(id, arguments.get(2), length)?;
                let helper = if kind.is_bigint() {
                    self.validate_view(id, receiver, "fill")?;
                    "nts_bigint_view_fill"
                } else {
                    "nts_view_fill"
                };
                self.call_runtime(
                    helper,
                    vec![receiver, value, from, to],
                    HirType::Void,
                    &origin,
                );
                Ok(receiver)
            }
            // `join`, which is a *read* of every element rather than a window
            // onto them -- so unlike `subarray` and `slice` it does not have to
            // answer what the result shares with the receiver. The runtime
            // reads elements through `nts_view_get`, which is the one place
            // that knows a view's width and offset.
            //
            // This is `internal/errors.ts:547`, which formats a `Uint8Array`
            // into an error message and stands at the head of the chain through
            // `inspectValueWithin` to `StringDecoder#constructor`.
            "join" => {
                let separator = self.join_separator(id, arguments)?;
                self.checked_array_join(id, self.view_join_helper(receiver), receiver, separator)
            }
            "toString" if arguments.is_empty() && self.view_element(receiver).is_some() => {
                self.lower_view_to_string(id, receiver)
            }
            other => Err(self.unsupported(
                id,
                &format!("`{other}` on a typed array, which this compiler does not provide yet"),
            )),
        }
    }

    fn view_join_helper(&self, receiver: ValueId) -> &'static str {
        if self.view_kind(receiver).is_some_and(ElementKind::is_bigint) {
            "nts_bigint_view_join_bounded"
        } else {
            "nts_view_join_bounded"
        }
    }

    pub(super) fn lower_view_to_string(
        &mut self,
        id: NodeId,
        receiver: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        // Array.prototype.toString calls the receiver's join. The builtin
        // join is known only when the source class cannot supply an override.
        if self
            .allocated_view_method_owner(id, receiver, &MemberKey::named("join"), "join")?
            .is_some()
        {
            return Err(self.unsupported(id, "typed array toString with an overridden join"));
        }
        self.validate_view(id, receiver, "join")?;
        let separator = self.join_separator(id, &[])?;
        self.checked_array_join(id, self.view_join_helper(receiver), receiver, separator)
    }

    /// `copyWithin` and `set`: the two that move bytes within storage the
    /// receiver may share with the source.
    ///
    /// Both are the family whose whole difficulty is that the ranges can
    /// intersect -- `copyWithin` with its destination past its source reads
    /// what it has already written, and `set` between two windows over one
    /// buffer does the same one level up, at two element widths. The runtime
    /// owns both answers; what is here is the arguments and their defaults.
    fn lower_view_move(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        if name == "copyWithin" {
            let Some(target_node) = arguments.first() else {
                return Err(self.unsupported(id, "a `copyWithin` with no target"));
            };
            let target = self.lower_expression(*target_node)?;
            let target = self.coerce(target, &HirType::NUMBER, id)?;
            let from = match arguments.get(1) {
                Some(node) => {
                    let value = self.lower_expression(*node)?;
                    self.coerce(value, &HirType::NUMBER, id)?
                }
                None => self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone()),
            };
            let to = match arguments.get(2) {
                Some(node) => {
                    let value = self.lower_expression(*node)?;
                    self.coerce(value, &HirType::NUMBER, id)?
                }
                None => {
                    self.call_runtime("nts_view_length", vec![receiver], HirType::NUMBER, &origin)
                }
            };
            return Ok(self.call_runtime(
                "nts_view_copy_within",
                vec![receiver, target, from, to],
                HirType::Void,
                &origin,
            ));
        }
        // `set`, between two views which may overlap at different element
        // widths -- the runtime snapshots the source when they share a buffer,
        // and converts *values* rather than bytes.
        {
            {
                let Some(source_node) = arguments.first() else {
                    return Err(self.unsupported(id, "a `set` with no source"));
                };
                let source = self.lower_expression(*source_node)?;
                let from_an_array = match &self.values[source.0 as usize].ty {
                    HirType::Managed(ManagedType::View(_)) => false,
                    HirType::Managed(ManagedType::Array(_)) => true,
                    _ => {
                        return Err(self.unsupported(
                            id,
                            "a `set` from something other than an array or a typed array",
                        ));
                    }
                };
                let offset = match arguments.get(1) {
                    Some(node) => {
                        let value = self.lower_expression(*node)?;
                        Some(self.coerce(value, &HirType::NUMBER, id)?)
                    }
                    None => None,
                };
                if from_an_array {
                    return self.lower_view_set_from_array(id, receiver, source, offset);
                }
                let count = self.runtime_call(
                    "nts_view_length",
                    vec![source],
                    HirType::NUMBER,
                    origin.clone(),
                );
                let offset = match self.view_set_start(id, receiver, count, offset)? {
                    Some(start) => start,
                    None => self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone()),
                };
                self.copy_view(id, receiver, source, offset)
            }
        }
    }

    pub(super) fn any_view_property(
        &mut self,
        id: NodeId,
        value: ValueId,
        member_name: &str,
    ) -> Result<ValueId, Diagnostic> {
        let anonymous = matches!(
            self.values[value.0 as usize].ty,
            HirType::Managed(ManagedType::AnyView)
        );
        if anonymous && member_name == "length" {
            return Err(self.unsupported(
                id,
                "`length` of an `ArrayBufferView`, whose element width the declaration does \
                 not give -- `byteLength` is the same question this type can answer",
            ));
        }
        if anonymous && let Some(read) = self.any_view_extent(id, value, member_name) {
            return read;
        }
        self.view_property(id, value, member_name)
    }

    pub(super) fn view_property(
        &mut self,
        id: NodeId,
        value: ValueId,
        member_name: &str,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        if member_name == "BYTES_PER_ELEMENT"
            && let HirType::Managed(ManagedType::View(element)) = &self.values[value.0 as usize].ty
        {
            return Ok(self.push(
                OpKind::ConstFloat(f64::from(element.width())),
                HirType::NUMBER,
                origin,
            ));
        }
        let (helper, ty) = match member_name {
            "length" => ("nts_view_length", HirType::NUMBER),
            "byteLength" => ("nts_view_byte_length", HirType::NUMBER),
            "byteOffset" => ("nts_view_byte_offset", HirType::NUMBER),
            "buffer" => ("nts_view_buffer", HirType::Managed(ManagedType::Buffer)),
            other => {
                return Err(self.unsupported(
                    id,
                    &format!("`{other}` on a typed array, which this compiler does not provide"),
                ));
            }
        };
        Ok(self.call_runtime(helper, vec![value], ty, &origin))
    }
}
