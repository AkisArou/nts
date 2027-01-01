//! Which builtin constructors can throw where they are written.
//!
//! A builtin has no body for the raising walk to read: its checks are emitted
//! in the function that constructs it, so that function is what can throw. One
//! predicate answers for all of them, and every reader of
//! [`raising_reachability`](super::raising_reachability) asks it: a
//! constructor one of them left out ended the program past a `try` around the
//! call that reached it.
//!
//! | Constructor | Throws |
//! |---|---|
//! | `Array` | a length that is not an integer in 0..2^32 |
//! | a typed array | a length out of range, a window outside its buffer, a detached source |
//! | `ArrayBuffer` | a length out of range, or past its `maxByteLength` |
//! | `DataView` | a window outside its buffer, a detached buffer |
//!
//! `SharedArrayBuffer` is refused where it is constructed. The others lower to
//! no check of their own: what an iterable, a callback or a conversion of an
//! argument throws is asked of the argument.
//!
//! A length known to be valid adds nothing, so a caller of `new
//! Uint8Array(64)` or `new Float64Array(xs.length)` tests for no throw. The
//! memory for it can still run out, which node reports as a `RangeError` too:
//! that ends the program by name.

use super::made_instance::NativeConstructor;
use super::typed_arrays::numeric_view_element;
use super::{FuncBuilder, HirType, ManagedType, NodeId, syntax};
use crate::hir::builtin::{element_width, typed_array_element};

/// The most elements an `Array` has.
const ARRAY_LIMIT: f64 = 4_294_967_295.0;
/// The bytes a constant length may ask for and still count as one the machine
/// gives.
const CONSTANT_BYTES: f64 = 1_073_741_824.0;

impl FuncBuilder<'_> {
    /// Whether the construction at `id` can throw in the body it is written
    /// in: `new X(...)`, `Array(...)`, and the `super(...)` or the `new` of a
    /// class that is a builtin's storage. Its arguments answer for themselves.
    pub(super) fn builtin_constructor_can_raise(&self, id: NodeId) -> bool {
        let Some(name) = self.builtin_constructed(id) else {
            return false;
        };
        let arguments = self.arguments_of(id);
        match name.as_str() {
            "Array" => self.array_length_can_raise(&arguments),
            "ArrayBuffer" | "SharedArrayBuffer" => !self.allocates_a_valid_buffer(&arguments),
            "DataView" => match arguments[..] {
                [buffer] => !self.is_a_fresh_buffer(buffer),
                _ => true,
            },
            _ => typed_array_element(&name)
                .is_some_and(|element| self.typed_array_can_raise(&element, &arguments)),
        }
    }

    /// The builtin whose constructor runs at `id`, by its global name.
    fn builtin_constructed(&self, id: NodeId) -> Option<String> {
        let site = self.invocation(id)?;
        if self.kind_of(site.callee) == Some(syntax::SUPER_KEYWORD) {
            return self
                .enclosing_class(id)
                .and_then(|class| self.native_constructor_above(class))
                .and_then(NativeConstructor::builtin);
        }
        if let Some(global) = self.checked_global_reference(site.callee) {
            return (global.library == nts_semantic_schema::Library::Es
                && (site.construct || global.name == "Array"))
                .then_some(global.name);
        }
        if !site.construct {
            return None;
        }
        self.referenced_value(site.callee)
            .and_then(|reference| self.referenced_declaration(reference.symbol))
            .filter(|class| self.kind_of(*class).is_some_and(super::declares_a_class))
            .and_then(|class| self.native_constructor_of(class))
            .and_then(NativeConstructor::builtin)
    }

    /// One number is a length; anything else is an element.
    fn array_length_can_raise(&self, arguments: &[NodeId]) -> bool {
        let spread = |at: &NodeId| self.kind_of(*at) == Some(syntax::SPREAD_ELEMENT);
        if arguments.iter().any(spread) {
            return arguments.iter().filter(|at| !spread(at)).count() < 2;
        }
        let &[length] = arguments else {
            return false;
        };
        self.type_of(length).is_none_or(|ty| {
            matches!(
                ty,
                HirType::Int { .. } | HirType::Float { .. } | HirType::Erased
            )
        }) && !self.is_a_valid_array_length(length)
    }

    /// An array length is validated at a write as well as a construction.
    pub(super) fn array_length_write_can_raise(&self, at: NodeId) -> bool {
        let Some(target) = self.written_target(at) else {
            return false;
        };
        let mut writes_length = false;
        self.visit_assignment_targets(target, &mut |leaf| {
            writes_length |= self.is_an_array_length_target(leaf);
        });
        if !writes_length {
            return false;
        }
        !matches!(self.children(at).as_slice(), [lhs, op, rhs]
            if self.kind_of(*op) == Some(syntax::EQUALS_TOKEN)
                && self.is_an_array_length_target(self.through_parentheses(*lhs))
                && self.is_a_valid_array_length(*rhs))
    }

    fn is_an_array_length_target(&self, node: NodeId) -> bool {
        let children = self.children(node);
        let [receiver, member] = children.as_slice() else {
            return false;
        };
        let length = match self.kind_of(node) {
            Some(syntax::PROPERTY_ACCESS_EXPRESSION) => {
                self.literal_name(*member).as_deref() == Some("length")
            }
            Some(syntax::ELEMENT_ACCESS_EXPRESSION) => {
                matches!(self.property_key(*member), Some(super::PropertyKey::Name(name)) if name == "length")
            }
            _ => false,
        };
        length
            && matches!(
                self.type_of(*receiver),
                Some(HirType::Managed(ManagedType::Array(_)))
            )
    }

    fn is_a_valid_array_length(&self, node: NodeId) -> bool {
        self.is_a_length(node)
            || self
                .constant_length(node)
                .is_some_and(|length| length.fract() == 0.0 && length <= ARRAY_LIMIT)
    }

    /// `new Uint8Array(...)` over a length, a buffer's window, or a copy.
    fn typed_array_can_raise(&self, element: &HirType, arguments: &[NodeId]) -> bool {
        let Some(&first) = arguments.first() else {
            return false;
        };
        match self.type_of(first) {
            Some(HirType::Int { .. } | HirType::Float { .. }) => {
                !self.is_a_valid_length(first, f64::from(element_width(element).unwrap_or(8)))
            }
            // A fresh buffer's own length has to be a multiple of the element.
            Some(HirType::Managed(ManagedType::Buffer)) => {
                arguments.len() != 1
                    || element_width(element) != Some(1)
                    || !self.is_a_fresh_buffer(first)
            }
            Some(HirType::Erased) | None => true,
            // Copying a view checks that its buffer is still there. An array
            // has no length its copy cannot have.
            Some(ty) => numeric_view_element(&ty).is_some(),
        }
    }

    fn allocates_a_valid_buffer(&self, arguments: &[NodeId]) -> bool {
        matches!(arguments, &[length] if self.is_a_valid_length(length, 1.0))
    }

    /// Whether `node` constructs an `ArrayBuffer` here, so that nothing can
    /// have detached it, and cannot throw doing so.
    fn is_a_fresh_buffer(&self, node: NodeId) -> bool {
        let node = self.through_parentheses(node);
        self.builtin_constructed(node).as_deref() == Some("ArrayBuffer")
            && self.allocates_a_valid_buffer(&self.arguments_of(node))
    }

    /// Whether a buffer of `node` elements of `width` bytes has a length the
    /// language allows.
    fn is_a_valid_length(&self, node: NodeId, width: f64) -> bool {
        self.is_a_length(node)
            || self
                .constant_length(node)
                .is_some_and(|length| length * width <= CONSTANT_BYTES)
    }

    /// The constant `node` is, where that is not negative and not NaN.
    fn constant_length(&self, node: NodeId) -> Option<f64> {
        let mut node = self.through_parentheses(node);
        if self.kind_of(node) == Some(syntax::IDENTIFIER) {
            node = self.const_initializer_of(self.node(node).symbol?)?;
        }
        self.constant_value(node, &rustc_hash::FxHashMap::default())
            .filter(|length| *length >= 0.0)
    }

    /// Whether `node` reads the length of something the program holds.
    fn is_a_length(&self, node: NodeId) -> bool {
        let node = self.through_parentheses(node);
        let children = self.children(node);
        let (Some(syntax::PROPERTY_ACCESS_EXPRESSION), [receiver, member]) =
            (self.kind_of(node), &children[..])
        else {
            return false;
        };
        let length = matches!(
            (
                self.literal_name(*member).as_deref(),
                self.type_of(*receiver)
            ),
            (
                Some("length"),
                Some(HirType::Managed(
                    ManagedType::Array(_) | ManagedType::String | ManagedType::View(_)
                ))
            ) | (
                Some("byteLength"),
                Some(HirType::Managed(ManagedType::View(_) | ManagedType::Buffer))
            )
        );
        length && !self.keeps_a_falsy_operand(*receiver)
    }
}

impl NativeConstructor {
    fn builtin(self) -> Option<String> {
        match self {
            Self::Builtin(global) => Some(global.name),
            Self::Source { .. } => None,
        }
    }
}
