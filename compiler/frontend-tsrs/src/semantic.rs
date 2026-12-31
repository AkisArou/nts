//! Direct semantic facts from one persistent capture checker per program.
//!
//! Views cannot cross a checking-thread boundary:
//! ```compile_fail
//! use nts_frontend_tsrs::Type;
//! fn require_send<T: Send>() {}
//! require_send::<Type<'static>>();
//! ```
//! A revision cannot change while a semantic view is still used:
//! ```compile_fail
//! use nts_frontend_tsrs::{Session, ProjectSpec, SourceChanges};
//! fn invalid(session: &mut Session, spec: ProjectSpec) {
//!     let checked = session.open(spec).unwrap();
//!     let paths: Vec<_> = checked.projects().flat_map(|p| p.files())
//!         .filter(|f| !f.is_default_library()).map(|f| f.path().to_owned()).collect();
//!     let checked = checked.start_diagnostics(nts_frontend_tsrs::DiagnosticScope::Files(&paths));
//!     let file = checked.projects().next().unwrap().files().next().unwrap();
//!     let ty = file.root().ty();
//!     session.revise(SourceChanges::default()).unwrap();
//!     let _ = ty.kind();
//! }
//! ```
//! A semantic view cannot remain in use across diagnostic finalization:
//! ```compile_fail
//! use nts_frontend_tsrs::{Session, ProjectSpec, DiagnosticScope};
//! fn invalid(session: &mut Session, spec: ProjectSpec) {
//!     let checked = session.open(spec).unwrap();
//!     let paths: Vec<_> = checked.projects().flat_map(|p| p.files())
//!         .filter(|f| !f.is_default_library()).map(|f| f.path().to_owned()).collect();
//!     let checked = checked.start_diagnostics(nts_frontend_tsrs::DiagnosticScope::Files(&paths));
//!     let file = checked.projects().next().unwrap().files().next().unwrap();
//!     let ty = file.root().ty();
//!     let finished = checked.finish();
//!     let _ = ty.kind();
//! }
//! ```
//! Finished views expose syntax and metadata, without checker services:
//! ```compile_fail
//! use nts_frontend_tsrs::{Session, ProjectSpec, DiagnosticScope};
//! fn invalid(session: &mut Session, spec: ProjectSpec) {
//!     let checked = session.open(spec).unwrap();
//!     let paths: Vec<_> = checked.projects().flat_map(|p| p.files())
//!         .filter(|f| !f.is_default_library()).map(|f| f.path().to_owned()).collect();
//!     let finished = checked.start_diagnostics(DiagnosticScope::Files(&paths)).finish();
//!     let file = finished.projects().next().unwrap().files().next().unwrap();
//!     let _ = file.root().ty();
//! }
//! ```

#[cfg(test)]
#[path = "semantic_test.rs"]
mod tests;

#[path = "semantic_graph.rs"]
mod graph;
pub use graph::*;

#[path = "symbol_name.rs"]
mod names;
pub use names::{InternalName, SymbolName};
pub use nts_semantic_schema::WellKnownSymbol;

use std::fmt;
use std::hash::{Hash, Hasher};

use tsrs_ast::{Symbol as NativeSymbol, SymbolFlags};
use tsrs_checker::{
    ObjectFlags, Signature as NativeSignature, Type as NativeType, TypeData, TypeFlags,
    TypeFormatFlags,
};
use tsrs_core::P;

use crate::{File, JsString, Node};
use nts_semantic_schema::AmbientMemberKind;

macro_rules! view {
    ($name:ident, $native:ty) => {
        #[derive(Clone, Copy)]
        pub struct $name<'p> {
            native: P<$native>,
            file: File<'p>,
        }
        impl fmt::Debug for $name<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name))
                    .field("program", &self.file.program_path())
                    .finish_non_exhaustive()
            }
        }
        impl PartialEq for $name<'_> {
            fn eq(&self, other: &Self) -> bool {
                self.native == other.native && self.file.same_program(other.file)
            }
        }
        impl Eq for $name<'_> {}
        impl Hash for $name<'_> {
            fn hash<H: Hasher>(&self, hash: &mut H) {
                self.native.hash(hash);
                self.file.program_identity().hash(hash);
            }
        }
    };
}
view!(Symbol, NativeSymbol);
view!(Type, NativeType);
view!(Signature, NativeSignature);

pub type Declaration<'p> = Node<'p>;

impl<'p> Node<'p> {
    #[must_use]
    pub fn constant(self) -> Option<Constant<'p>> {
        let file = self.source_file();
        let value = file.with_checker(|c| c.get_constant_value(self.native))?;
        match value {
            tsrs_checker::LiteralValue::Number(value) => Some(Constant::Number(value.0)),
            tsrs_checker::LiteralValue::String(text) => {
                Some(Constant::String(file.intern_string(text.as_bytes())))
            }
            tsrs_checker::LiteralValue::Boolean(_) | tsrs_checker::LiteralValue::BigInt(_) => None,
        }
    }
    #[must_use]
    pub fn symbol(self) -> Option<Symbol<'p>> {
        let file = self.source_file();
        let native = file.with_checker(|c| c.get_symbol_at_location_exported(self.native));
        // A static `in` probe names a global property, although TypeScript's
        // symbol-at-location does not attach that property to its string key.
        // Authenticate the receiver through the same checked builtin identity
        // as every other globalThis consumer; a local spelling is no proof.
        let native = native.or_else(|| {
            let tsrs_ast::NodeData::StringLiteral(key) = self.native.data() else {
                return None;
            };
            let parent = self.parent()?;
            let tsrs_ast::NodeData::BinaryExpression(binary) = parent.native.data() else {
                return None;
            };
            if binary.left != self.native
                || binary.operator_token.kind() != tsrs_ast::Kind::InKeyword
            {
                return None;
            }
            let receiver = Node::new(binary.right(), file).symbol()?;
            if receiver.builtin_binding() != Some(BuiltinBinding::GlobalThis) {
                return None;
            }
            file.with_checker(|c| {
                c.get_global_symbol_exported(key.text(), SymbolFlags::Value, None)
            })
        });
        native.map(|native| Symbol::new(native, file))
    }
    #[must_use]
    pub fn ty(self) -> Type<'p> {
        let file = self.source_file();
        Type {
            native: file.with_checker(|c| c.get_type_at_location(self.native)),
            file,
        }
    }
    /// The signature this function-like declaration itself declares -- for an
    /// overload's implementation, its own parameters and type parameters rather
    /// than the overload set's first signature, which is what [`Self::ty`]'s
    /// call signatures begin with.
    #[must_use]
    pub fn declared_signature(self) -> Option<Signature<'p>> {
        if !matches!(
            self.native.kind(),
            tsrs_ast::Kind::FunctionDeclaration
                | tsrs_ast::Kind::MethodDeclaration
                | tsrs_ast::Kind::MethodSignature
        ) {
            return None;
        }
        let file = self.source_file();
        Some(Signature {
            native: file.with_checker(|c| c.get_signature_from_declaration_exported(self.native)),
            file,
        })
    }
    #[must_use]
    pub fn resolved_signature(self) -> Option<Signature<'p>> {
        if !matches!(
            self.native.kind(),
            tsrs_ast::Kind::CallExpression
                | tsrs_ast::Kind::NewExpression
                | tsrs_ast::Kind::TaggedTemplateExpression
        ) {
            return None;
        }
        let file = self.source_file();
        Some(Signature {
            native: file.with_checker(|c| c.get_resolved_signature_exported(self.native)),
            file,
        })
    }
    #[must_use]
    pub fn type_text(self) -> String {
        let text = self.source_file().with_checker(|c| {
            let ty = c.get_type_at_location(self.native);
            c.type_to_string_ex_exported(ty, Some(self.native), TypeFormatFlags::None, None)
        });
        crate::strings::display(text.as_bytes())
    }
}

/// A bare reference whose checker binding is erased by namespace emission.
#[derive(Debug)]
pub enum AmbientReference {
    Read,
    Write,
}

/// A checked runtime identity and the result of comparing its type.
#[derive(Debug)]
pub struct AmbientSupplier<'p> {
    pub symbol: Symbol<'p>,
    pub mismatch: Option<(String, String)>,
}

impl<'p> Node<'p> {
    #[must_use]
    pub fn ambient_reference(self, symbol: Symbol<'p>) -> Option<AmbientReference> {
        use tsrs_ast::{Kind, ModifierFlags, NodeFlags};

        // Const enum members are substituted at the access during emit.
        // The ambient enum's name need not survive as a runtime binding.
        if self.native.kind() != Kind::Identifier
            || !symbol.native.flags().intersects(
                SymbolFlags::Variable
                    | SymbolFlags::Class
                    | SymbolFlags::RegularEnum
                    | SymbolFlags::Module
                    | SymbolFlags::Function,
            )
            || symbol.native.parent().is_some()
            || !symbol
                .native
                .value_declaration()
                .is_some_and(|declaration| {
                    declaration.flags().intersects(NodeFlags::Ambient)
                        || declaration
                            .modifier_flags()
                            .intersects(ModifierFlags::Ambient)
                })
        {
            return None;
        }
        let shorthand = self.native.parent().is_some_and(|parent| {
            parent.kind() == Kind::ShorthandPropertyAssignment && parent.name() == Some(self.native)
        });
        if !shorthand
            && (tsrs_ast::is_declaration_name(self.native)
                || tsrs_ast::is_identifier_name(self.native)
                || !tsrs_ast::is_in_expression_context(self.native))
        {
            return None;
        }
        let mut erased = false;
        for declaration in symbol.declarations() {
            if let Some(emits) = declaration.value_declaration() {
                let namespace =
                    std::iter::successors(declaration.native.parent(), |at| at.parent())
                        .find(|at| at.kind() == Kind::ModuleBlock)?;
                if emits || namespace.flags().intersects(NodeFlags::Ambient) {
                    return None;
                }
                let statement = std::iter::successors(Some(declaration.native), |at| at.parent())
                    .find(|at| at.parent() == Some(namespace))?;
                if statement.modifier_flags().intersects(ModifierFlags::Export) {
                    return None;
                }
                erased = true;
            }
        }
        if !erased {
            return None;
        }
        Some(if self.is_value_write_target() {
            AmbientReference::Write
        } else {
            AmbientReference::Read
        })
    }

    fn outer_value_expression(self) -> P<tsrs_ast::Node> {
        use tsrs_ast::Kind;
        let mut expression = self.native;
        while let Some(wrapper) = expression.parent()
            && matches!(
                wrapper.kind(),
                Kind::ParenthesizedExpression
                    | Kind::AsExpression
                    | Kind::TypeAssertionExpression
                    | Kind::SatisfiesExpression
                    | Kind::NonNullExpression
            )
            && wrapper.expression() == Some(expression)
        {
            expression = wrapper;
        }
        expression
    }

    #[must_use]
    pub fn is_value_write_target(self) -> bool {
        tsrs_ast::is_assignment_target(self.outer_value_expression())
    }

    #[must_use]
    pub fn shorthand_value_symbol(self) -> Option<Symbol<'p>> {
        let parent = self.native.parent()?;
        if self.native.kind() != tsrs_ast::Kind::Identifier
            || parent.kind() != tsrs_ast::Kind::ShorthandPropertyAssignment
            || parent.name() != Some(self.native)
        {
            return None;
        }
        let file = self.source_file();
        let symbol = file
            .with_checker(|checker| checker.get_shorthand_assignment_value_symbol(Some(parent)))?;
        Some(Symbol::new(symbol, file))
    }

    /// The member access that uses this expression as its receiver.
    #[must_use]
    pub fn enclosing_member_access(self) -> Option<(Self, Self)> {
        use tsrs_ast::Kind;

        let receiver = self.outer_value_expression();
        let parent = receiver.parent()?;
        let key = match parent.kind() {
            Kind::PropertyAccessExpression => parent.name()?,
            Kind::ElementAccessExpression => {
                parent.as_element_access_expression().argument_expression
            }
            _ => return None,
        };
        if parent.expression() != Some(receiver) {
            return None;
        }
        let file = self.source_file();
        Some((Self::new(parent, file), Self::new(key, file)))
    }

    #[must_use]
    pub fn checked_member(self) -> Option<Symbol<'p>> {
        use tsrs_ast::Kind;

        let access = self.native.parent()?;
        if access.kind() != Kind::ElementAccessExpression {
            return self.symbol();
        }
        let file = self.source_file();
        let member = file.with_checker(|checker| {
            let key = checker.get_type_at_location(self.native);
            if !tsrs_checker::is_type_usable_as_property_name_exported(key) {
                return None;
            }
            let receiver = checker.get_type_at_location(access.expression()?);
            checker.get_property_of_type_exported(
                receiver,
                &tsrs_checker::get_property_name_from_type_exported(key),
            )
        })?;
        Some(Symbol::new(member, file))
    }

    #[must_use]
    pub fn is_function_declaration(self) -> bool {
        self.native.kind() == tsrs_ast::Kind::FunctionDeclaration
    }

    /// The bound local tables are per declaration occurrence, including the
    /// individual bodies of merged namespaces. Consult those, never the merged
    /// export table, for a bare identifier that survived namespace emission.
    #[must_use]
    pub fn ambient_supplier(self, ambient: Symbol<'p>) -> Option<AmbientSupplier<'p>> {
        let file = self.source_file();
        let name = ambient.native.name();
        let lexical = {
            let _scope = file.native_scope();
            let mut child = self.native;
            let mut supplier = None;
            while let Some(scope) = child.parent() {
                if let Some(candidate) = scope.locals().and_then(|table| table.lookup(name))
                    && !tsrs_ast::is_global_source_file(scope)
                    && self.emits_lexical_binding(candidate, scope, child)
                {
                    supplier = Some(candidate);
                    break;
                }
                child = scope;
            }
            supplier
        };
        let supplier = if let Some(local) = lexical {
            Symbol::new(local, file)
        } else {
            let global = file.with_checker(|checker| {
                checker.get_global_symbol_exported(name, SymbolFlags::Value, None)
            })?;
            Symbol::new(global, file).local_declaration_symbol()
        };
        if supplier == ambient {
            return None;
        }
        // The global table also owns the emitted top-level bindings of
        // scripts. A script const has the same literal type as a module const.
        let source = lexical.is_some()
            || supplier.declarations().any(|declaration| {
                declaration.value_declaration() == Some(true)
                    && !declaration.source_file().is_default_library()
            });
        let mismatch = file.with_checker(|checker| {
            let expected = checker.get_type_of_symbol_exported(ambient.native);
            let actual = checker.get_type_of_symbol_exported(supplier.value_symbol());
            let matches = if source {
                checker.is_type_identical_to(actual, expected)
                    || checker.get_base_type_of_literal_type_exported(actual) == expected
            } else {
                actual == expected
            };
            (!matches).then(|| {
                let mut display = |ty| {
                    let text = checker.type_to_string_ex_exported(
                        ty,
                        Some(self.native),
                        TypeFormatFlags::None,
                        None,
                    );
                    crate::strings::display(text.as_bytes())
                };
                (display(expected), display(actual))
            })
        });
        Some(AmbientSupplier {
            symbol: supplier,
            mismatch,
        })
    }

    fn emits_lexical_binding(
        self,
        candidate: P<NativeSymbol>,
        scope: P<tsrs_ast::Node>,
        child: P<tsrs_ast::Node>,
    ) -> bool {
        use tsrs_ast::Kind;

        let file = self.source_file();
        if candidate.flags().intersects(SymbolFlags::Alias) {
            return file.emits_import_alias(candidate);
        }
        // Namespace-exported variables are emitted as properties, including in
        // their own namespace block. Lowered module exports can substitute
        // an object property as well. Functions and classes have local bindings.
        let exports_to_object = matches!(scope.kind(), Kind::ModuleDeclaration | Kind::ModuleBlock)
            || (scope.kind() == Kind::SourceFile && !file.keeps_es_import_bindings());
        if exports_to_object
            && candidate
                .export_symbol()
                .is_some_and(|export| export.flags().intersects(SymbolFlags::Variable))
        {
            return false;
        }
        if candidate.flags().intersects(SymbolFlags::ConstEnum) && !file.preserves_const_enums() {
            return false;
        }
        let parameter_environment =
            tsrs_ast::is_function_like(Some(scope)) && scope.body() != Some(child);
        Symbol::new(candidate, file)
            .declarations()
            .any(|declaration| {
                declaration.value_declaration() == Some(true)
                    && (!parameter_environment
                        || std::iter::successors(Some(declaration.native), |at| at.parent())
                            .take_while(|at| *at != scope)
                            .any(|at| at.kind() == Kind::Parameter))
            })
    }
}

impl<'p> File<'p> {
    #[must_use]
    pub fn module_symbol(self) -> Option<Symbol<'p>> {
        self.root().symbol()
    }
}

impl<'p> Symbol<'p> {
    fn is_static_member(self) -> bool {
        self.declarations().any(|declaration| {
            declaration
                .native
                .modifier_flags()
                .intersects(tsrs_ast::ModifierFlags::Static)
        })
    }

    #[must_use]
    pub fn ambient_member_kind(self) -> Option<AmbientMemberKind> {
        if self.is_static_member() {
            Some(AmbientMemberKind::Static)
        } else if self
            .owner()
            .is_some_and(|owner| owner.classification().module)
        {
            Some(AmbientMemberKind::Namespace)
        } else {
            None
        }
    }

    fn const_initializer(self) -> Option<P<tsrs_ast::Node>> {
        use tsrs_ast::{Kind, OuterExpressionKinds, skip_outer_expressions};

        let declaration = self.native.value_declaration()?;
        if declaration.kind() != Kind::VariableDeclaration || !tsrs_ast::is_var_const(declaration) {
            return None;
        }
        Some(skip_outer_expressions(
            declaration.initializer()?,
            OuterExpressionKinds::Parentheses | OuterExpressionKinds::Assertions,
        ))
    }

    fn const_alias_target(self) -> Option<Self> {
        let initializer = self.const_initializer()?;
        if initializer.kind() != tsrs_ast::Kind::Identifier {
            return None;
        }
        self.file.node_view(initializer)?.symbol()
    }

    fn runtime_member_owner(self) -> Option<Self> {
        let mut current = self;
        let mut seen = std::collections::HashSet::new();
        while seen.insert((current.native.addr(), current.file.program_identity())) {
            match current
                .exported_declaration()
                .or_else(|| current.alias_target())
                .or_else(|| current.const_alias_target())
            {
                Some(next) => current = next,
                None => return Some(current),
            }
        }
        None
    }

    fn value_symbol(self) -> P<NativeSymbol> {
        self.native.export_symbol().unwrap_or(self.native)
    }

    /// The separate checked symbol used by references to an exported
    /// declaration. The binder's local symbol still owns the binding name.
    #[must_use]
    pub fn exported_declaration(self) -> Option<Self> {
        self.native
            .export_symbol()
            .map(|symbol| Self::new(symbol, self.file))
    }

    fn local_declaration_symbol(self) -> Self {
        self.declarations()
            .filter_map(|declaration| declaration.native.local_symbol())
            .find(|local| local.export_symbol() == Some(self.native))
            .map_or(self, |local| Self::new(local, self.file))
    }

    /// Ask for the member on the supplier's checked type. For source class
    /// statics this is a member declaration, not proof of the class value.
    /// Lowering establishes that from the supplier binding.
    #[must_use]
    pub fn supplier_member(self, checked: Self) -> Option<(AmbientMemberKind, Self)> {
        use tsrs_ast::Kind;

        if let Some(member) = self.member_on_value_type(checked)
            && member.is_static_member()
        {
            return Some((AmbientMemberKind::Static, member));
        }
        let owner = self.runtime_member_owner()?;
        let namespace = owner.classification().module
            && owner.declarations().any(|declaration| {
                declaration.native.kind() == Kind::SourceFile
                    || (declaration.native.kind() == Kind::ModuleDeclaration
                        && declaration.value_declaration() == Some(true))
            });
        if !namespace {
            return None;
        }
        Some((
            AmbientMemberKind::Namespace,
            owner.member_on_value_type(checked)?,
        ))
    }

    fn member_on_value_type(self, checked: Self) -> Option<Self> {
        let property = self.file.with_checker(|checker| {
            let ty = checker.get_type_of_symbol_exported(self.value_symbol());
            checker.get_property_of_type_exported(ty, checked.native.name())
        })?;
        Some(Self::new(property, self.file))
    }

    /// A separate source-file ambient value can name a real global at runtime.
    /// Nested containers may have an enclosing lexical runtime supplier instead.
    /// The checker supplies the global identity and exact checked type equality.
    #[must_use]
    pub fn ambient_global(self) -> Option<(Self, bool)> {
        let class = self.classification();
        // A module export or a member has its own runtime supplier. It is not
        // an erased free declaration in the importing module's lexical scope.
        if self.native.parent().is_some()
            || class.alias
            || class.function
            || !(class.variable || class.class || class.module)
        {
            return None;
        }
        // A program-written ambient function is an external function binding
        // in nts. Its declaration supplies that route independently of globals.
        let mut value = false;
        for declaration in self.declarations() {
            if let Some(emits) = declaration.value_declaration() {
                if emits {
                    return None;
                }
                let container =
                    std::iter::successors(declaration.native.parent(), |node| node.parent()).find(
                        |node| {
                            !matches!(
                                node.kind(),
                                tsrs_ast::Kind::VariableDeclarationList
                                    | tsrs_ast::Kind::VariableStatement
                            )
                        },
                    )?;
                if container.kind() != tsrs_ast::Kind::SourceFile {
                    return None;
                }
                value = true;
            }
        }
        if !value {
            return None;
        }
        let (native, identical) = self.file.with_checker(|checker| {
            let global =
                checker.get_global_symbol_exported(self.native.name(), SymbolFlags::Value, None)?;
            let global = checker.get_merged_symbol_exported(global);
            (global != self.native).then(|| {
                (
                    global,
                    checker.get_type_of_symbol_exported(self.native)
                        == checker.get_type_of_symbol_exported(global),
                )
            })
        })?;
        Some((Self::new(native, self.file), identical))
    }

    /// The declaring owner's checked identity. Inherited accesses retain the
    /// actual member's owner; source members with the same name stay distinct.
    #[must_use]
    pub fn owner(self) -> Option<Self> {
        self.native
            .parent()
            .map(|native| Self::new(native, self.file))
    }

    /// Relate a constructor-interface owner to its actual global value. The
    /// prototype supplies a candidate identity, then exact checked type
    /// equality proves the relation. No naming convention is consulted.
    #[must_use]
    pub fn constructor_value(self) -> Option<Self> {
        let meanings = self.global_bindings();
        if !meanings.type_ || meanings.value {
            return None;
        }
        let native = self.file.with_checker(|checker| {
            let owner = checker.get_declared_type_of_symbol_exported(self.native);
            let prototype = checker.get_property_of_type_exported(owner, "prototype")?;
            let prototype_type = checker.get_type_of_symbol_exported(prototype);
            let candidate = prototype_type.symbol()?;
            let value =
                checker.get_global_symbol_exported(candidate.name(), SymbolFlags::Value, None)?;
            (checker.get_merged_symbol_exported(candidate)
                == checker.get_merged_symbol_exported(value)
                && checker.get_type_of_symbol_exported(value) == owner)
                .then_some(value)
        })?;
        Some(Self::new(native, self.file))
    }

    /// Exact membership in this checked program's global value/type tables.
    /// A local alias keeps its own scope; follow `alias_target` to ask about
    /// its actual supplier. These are binding facts, never builtin availability
    /// or proof that an ambient declaration has no source implementation.
    #[must_use]
    pub fn global_bindings(self) -> GlobalBindings {
        self.file.with_checker(|checker| {
            let mut contains = |meaning| {
                checker
                    .get_global_symbol_exported(self.native.name(), meaning, None)
                    .is_some_and(|symbol| checker.get_merged_symbol_exported(symbol) == self.native)
            };
            GlobalBindings {
                value: contains(SymbolFlags::Value),
                type_: contains(SymbolFlags::Type),
            }
        })
    }

    /// A built-in binding by checker identity, never by its written name alone.
    #[must_use]
    pub fn builtin_binding(self) -> Option<BuiltinBinding> {
        let binding = self.file.with_checker(|checker| {
            if self.native == checker.get_undefined_symbol() {
                return Some(BuiltinBinding::Undefined);
            }
            if self.native == checker.get_arguments_symbol() {
                return Some(BuiltinBinding::Arguments);
            }
            let binding = match self.native.name().as_bytes() {
                b"NaN" => BuiltinBinding::NaN,
                b"Infinity" => BuiltinBinding::Infinity,
                b"globalThis" => BuiltinBinding::GlobalThis,
                _ => return None,
            };
            let global =
                checker.get_global_symbol_exported(self.native.name(), SymbolFlags::Value, None)?;
            (checker.get_merged_symbol_exported(global) == self.native).then_some(binding)
        })?;
        if matches!(
            binding,
            BuiltinBinding::NaN | BuiltinBinding::Infinity | BuiltinBinding::GlobalThis
        ) && self.declarations().any(|declaration| {
            !declaration.source_file().is_default_library()
                && declaration.value_declaration() == Some(true)
        }) {
            return None;
        }
        if matches!(binding, BuiltinBinding::NaN | BuiltinBinding::Infinity)
            && !self
                .declarations()
                .any(|declaration| declaration.source_file().is_default_library())
        {
            return None;
        }
        Some(binding)
    }
    fn new(native: P<NativeSymbol>, file: File<'p>) -> Self {
        let native = file.with_checker(|c| c.get_merged_symbol_exported(native));
        Self { native, file }
    }
    #[must_use]
    pub fn name(self) -> SymbolName<'p> {
        self.name_in(names::NameTable::Automatic)
    }
    #[must_use]
    pub fn classification(self) -> SymbolClassification {
        let flags = self.file.with_checker(|_| self.native.flags());
        SymbolClassification {
            alias: flags.intersects(SymbolFlags::Alias),
            module: flags.intersects(SymbolFlags::Module),
            type_literal: flags.intersects(SymbolFlags::TypeLiteral),
            object_literal: flags.intersects(SymbolFlags::ObjectLiteral),
            method: flags.intersects(SymbolFlags::Method),
            getter: flags.intersects(SymbolFlags::GetAccessor),
            setter: flags.intersects(SymbolFlags::SetAccessor),
            optional: flags.intersects(SymbolFlags::Optional),
            variable: flags.intersects(SymbolFlags::Variable),
            function: flags.intersects(SymbolFlags::Function),
            class: flags.intersects(SymbolFlags::Class),
            interface: flags.intersects(SymbolFlags::Interface),
            type_alias: flags.intersects(SymbolFlags::TypeAlias),
            enum_: flags.intersects(SymbolFlags::Enum),
            property: flags.intersects(SymbolFlags::Property),
        }
    }
    pub fn declarations(self) -> impl ExactSizeIterator<Item = Declaration<'p>> {
        let declarations = self.file.with_checker(|_| self.native.declarations());
        declarations.iter().map(move |&native| {
            self.file
                .node_view(native)
                .expect("bound declarations retain a parent chain into this capture checker's registered program sources")
        })
    }
    #[must_use]
    pub fn alias_target(self) -> Option<Self> {
        if !self.classification().alias {
            return None;
        }
        let native = self
            .file
            .with_checker(|c| c.get_aliased_symbol(self.native));
        Some(Self::new(native, self.file))
    }
    #[must_use]
    pub fn exports(self) -> Vec<Export<'p>> {
        if !self.classification().module {
            return Vec::new();
        }
        self.file
            .with_checker(|c| {
                let mut exports = c.get_exports_of_module_exported(self.native);
                if let Some(assignment) = self.native.exports().and_then(|table| {
                    table
                        .get()
                        .get(tsrs_ast::INTERNAL_SYMBOL_NAME_EXPORT_EQUALS)
                }) && !exports.contains(&assignment)
                {
                    exports.push(assignment);
                }
                exports
            })
            .into_iter()
            .map(|native| {
                let symbol = Self::new(native, self.file);
                Export {
                    name: symbol.name_in(names::NameTable::Export),
                    symbol,
                }
            })
            .collect()
    }
    #[must_use]
    pub fn ty(self) -> Type<'p> {
        Type {
            native: self
                .file
                .with_checker(|c| c.get_type_of_symbol(self.native)),
            file: self.file,
        }
    }
    #[must_use]
    pub fn ty_at(self, location: Node<'p>) -> Option<Type<'p>> {
        self.file.assert_same_program(location.source_file());
        self.file
            .with_checker(|c| c.get_type_of_symbol_at_location(self.native, Some(location.native)))
            .map(|native| Type {
                native,
                file: self.file,
            })
    }
    #[must_use]
    pub fn declared_type(self) -> Option<Type<'p>> {
        let flags = self.file.with_checker(|_| self.native.flags());
        if !flags.intersects(SymbolFlags::Type) {
            return None;
        }
        Some(Type {
            native: self
                .file
                .with_checker(|c| c.get_declared_type_of_symbol_exported(self.native)),
            file: self.file,
        })
    }
    #[must_use]
    pub fn readonly(self) -> bool {
        self.file
            .with_checker(|c| c.is_readonly_symbol_exported(self.native))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinBinding {
    Undefined,
    NaN,
    Infinity,
    GlobalThis,
    Arguments,
}

/// Independent meanings of the actual global binding, not its written name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlobalBindings {
    pub value: bool,
    pub type_: bool,
}

#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "merged symbols combine independent semantic categories"
)]
pub struct SymbolClassification {
    pub alias: bool,
    pub module: bool,
    pub type_literal: bool,
    pub object_literal: bool,
    pub method: bool,
    pub getter: bool,
    pub setter: bool,
    pub optional: bool,
    pub variable: bool,
    pub function: bool,
    pub class: bool,
    pub interface: bool,
    pub type_alias: bool,
    pub enum_: bool,
    pub property: bool,
}
#[derive(Debug, Clone, Copy)]
pub struct Export<'p> {
    pub name: SymbolName<'p>,
    pub symbol: Symbol<'p>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeKind {
    Any,
    Unknown,
    Never,
    Void,
    Undefined,
    Null,
    Boolean,
    String,
    Number,
    BigInt,
    Symbol,
    UniqueSymbol,
    Literal,
    TypeParameter,
    Union,
    Intersection,
    Tuple,
    Reference,
    Object,
    Conditional,
    IndexedAccess,
    /// `keyof T`, for a `T` whose members are not known yet.
    KeyOf,
    Template,
    Substitution,
    NonPrimitive,
    /// A builder must emit a named unsupported-type refusal, never erase it or substitute any.
    Other,
}

#[derive(Debug, Clone, Copy)]
pub enum TypeLiteral<'p> {
    String(JsString<'p>),
    Number(f64),
    Boolean(bool),
    BigInt { negative: bool, digits: &'p str },
}

impl<'p> Type<'p> {
    #[must_use]
    pub fn kind(self) -> TypeKind {
        self.file.with_checker(|_| {
            let flags = self.native.flags.get();
            if flags.intersects(
                TypeFlags::StringLiteral
                    | TypeFlags::NumberLiteral
                    | TypeFlags::BooleanLiteral
                    | TypeFlags::BigIntLiteral,
            ) {
                return TypeKind::Literal;
            }
            for (native, kind) in [
                (TypeFlags::Any, TypeKind::Any),
                (TypeFlags::Unknown, TypeKind::Unknown),
                (TypeFlags::Never, TypeKind::Never),
                (TypeFlags::Void, TypeKind::Void),
                (TypeFlags::Undefined, TypeKind::Undefined),
                (TypeFlags::Null, TypeKind::Null),
                (TypeFlags::Boolean, TypeKind::Boolean),
                (TypeFlags::String, TypeKind::String),
                (TypeFlags::Number | TypeFlags::Enum, TypeKind::Number),
                (TypeFlags::BigInt, TypeKind::BigInt),
                (TypeFlags::UniqueESSymbol, TypeKind::UniqueSymbol),
                (TypeFlags::ESSymbol, TypeKind::Symbol),
                (TypeFlags::TypeParameter, TypeKind::TypeParameter),
                (TypeFlags::Union, TypeKind::Union),
                (TypeFlags::Intersection, TypeKind::Intersection),
                (TypeFlags::Conditional, TypeKind::Conditional),
                (TypeFlags::IndexedAccess, TypeKind::IndexedAccess),
                (TypeFlags::Index, TypeKind::KeyOf),
                (TypeFlags::TemplateLiteral, TypeKind::Template),
                (TypeFlags::Substitution, TypeKind::Substitution),
                (TypeFlags::NonPrimitive, TypeKind::NonPrimitive),
            ] {
                if flags.intersects(native) {
                    return kind;
                }
            }
            if self.native.is_tuple_type() {
                TypeKind::Tuple
            } else if self
                .native
                .object_flags()
                .intersects(ObjectFlags::Reference)
            {
                TypeKind::Reference
            } else if flags.intersects(TypeFlags::Object) {
                TypeKind::Object
            } else {
                TypeKind::Other
            }
        })
    }
    #[must_use]
    pub fn symbol(self) -> Option<Symbol<'p>> {
        self.file
            .with_checker(|_| self.native.symbol())
            .map(|native| Symbol::new(native, self.file))
    }
    /// An ECMAScript symbol key by its default-library declaration.
    /// User unique symbols and new `SymbolConstructor` augmentations are None.
    #[must_use]
    pub fn well_known_symbol(self) -> Option<WellKnownSymbol> {
        if self.kind() != TypeKind::UniqueSymbol {
            return None;
        }
        self.symbol()?.declarations().find_map(|declaration| {
            if declaration.native.kind() != tsrs_ast::Kind::PropertySignature
                || !declaration.source_file().is_default_library()
            {
                return None;
            }
            let interface = declaration.parent()?;
            if interface.native.kind() != tsrs_ast::Kind::InterfaceDeclaration
                || interface
                    .child(crate::ChildRole::InterfaceDeclarationName)?
                    .name_text()
                    != Some("SymbolConstructor")
            {
                return None;
            }
            let name = declaration
                .child(crate::ChildRole::PropertySignatureDeclarationName)?
                .name_text()?;
            Some(match name {
                "asyncIterator" => WellKnownSymbol::AsyncIterator,
                "hasInstance" => WellKnownSymbol::HasInstance,
                "isConcatSpreadable" => WellKnownSymbol::IsConcatSpreadable,
                "iterator" => WellKnownSymbol::Iterator,
                "match" => WellKnownSymbol::Match,
                "matchAll" => WellKnownSymbol::MatchAll,
                "replace" => WellKnownSymbol::Replace,
                "search" => WellKnownSymbol::Search,
                "species" => WellKnownSymbol::Species,
                "split" => WellKnownSymbol::Split,
                "toPrimitive" => WellKnownSymbol::ToPrimitive,
                "toStringTag" => WellKnownSymbol::ToStringTag,
                "unscopables" => WellKnownSymbol::Unscopables,
                "dispose" => WellKnownSymbol::Dispose,
                "asyncDispose" => WellKnownSymbol::AsyncDispose,
                _ => return None,
            })
        })
    }
    #[must_use]
    pub fn non_inferrable(self) -> bool {
        self.file.with_checker(|_| {
            self.native
                .object_flags()
                .intersects(ObjectFlags::NonInferrableType)
        })
    }
    #[must_use]
    pub fn evolving_any(self) -> bool {
        self.file.with_checker(|_| {
            let objects = self.native.object_flags();
            objects.intersects(ObjectFlags::EvolvingArray)
                || (self.native.flags.get().intersects(TypeFlags::Any)
                    && objects.intersects(ObjectFlags::NonInferrableType))
        })
    }
    #[must_use]
    pub fn literal(self) -> Option<TypeLiteral<'p>> {
        let value = self.file.with_checker(|_| match self.native.data() {
            TypeData::Literal(data) => data.value(),
            TypeData::Intrinsic(data)
                if self
                    .native
                    .flags
                    .get()
                    .intersects(TypeFlags::BooleanLiteral) =>
            {
                match data.intrinsic_name() {
                    "true" => Some(tsrs_checker::LiteralValue::Boolean(true)),
                    "false" => Some(tsrs_checker::LiteralValue::Boolean(false)),
                    _ => None,
                }
            }
            _ => None,
        })?;
        Some(match value {
            tsrs_checker::LiteralValue::String(text) => {
                TypeLiteral::String(self.file.intern_string(text.as_bytes()))
            }
            tsrs_checker::LiteralValue::Number(value) => TypeLiteral::Number(value.0),
            tsrs_checker::LiteralValue::Boolean(value) => TypeLiteral::Boolean(value),
            tsrs_checker::LiteralValue::BigInt(value) => TypeLiteral::BigInt {
                negative: value.negative,
                digits: if value.base10_value.is_empty() {
                    "0"
                } else {
                    value.base10_value
                },
            },
        })
    }
    #[must_use]
    pub fn signatures(self, kind: SignatureKind) -> Vec<Signature<'p>> {
        let native_kind = match kind {
            SignatureKind::Call => tsrs_checker::SignatureKind::Call,
            SignatureKind::Construct => tsrs_checker::SignatureKind::Construct,
        };
        self.file
            .with_checker(|c| c.get_signatures_of_type(self.native, native_kind))
            .iter()
            .map(|&native| Signature {
                native,
                file: self.file,
            })
            .collect()
    }
    #[must_use]
    pub fn assignable_to(self, target: Self) -> bool {
        self.file.assert_same_program(target.file);
        self.file
            .with_checker(|c| c.is_type_assignable_to_exported(self.native, target.native))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignatureKind {
    Call,
    Construct,
}
#[derive(Debug, Clone)]
pub struct Parameter<'p> {
    pub symbol: Symbol<'p>,
    pub name: SymbolName<'p>,
    pub ty: Type<'p>,
    pub declarations: Vec<Declaration<'p>>,
    /// The symbol's Optional flag or a written `?`, independent of arity.
    pub optional: bool,
    /// A written default value; distinct from a question-optional parameter.
    pub has_initializer: bool,
    pub rest: bool,
}
impl<'p> Signature<'p> {
    #[must_use]
    pub fn predicate(self) -> Option<TypePredicate<'p>> {
        use tsrs_checker::TypePredicateKind;
        let (kind, index, name, ty) = self.file.with_checker(|c| {
            let predicate = c.get_type_predicate_of_signature_exported(self.native)?;
            Some((
                predicate.kind(),
                predicate.parameter_index(),
                predicate.parameter_name(),
                predicate.type_(),
            ))
        })?;
        let subject = match kind {
            TypePredicateKind::This | TypePredicateKind::AssertsThis => PredicateSubject::This,
            TypePredicateKind::Identifier | TypePredicateKind::AssertsIdentifier => {
                let name = self.file.intern_string(name.as_bytes());
                // The native checker keeps malformed written predicates: a
                // missing parameter index is the subject of its TS1225 error.
                match index {
                    Some(index) => PredicateSubject::Parameter { name, index },
                    None => PredicateSubject::UnresolvedIdentifier { name },
                }
            }
        };
        Some(TypePredicate {
            asserts: matches!(
                kind,
                TypePredicateKind::AssertsThis | TypePredicateKind::AssertsIdentifier
            ),
            subject,
            narrowed_type: ty.map(|native| Type {
                native,
                file: self.file,
            }),
        })
    }
    #[must_use]
    pub fn declaration(self) -> Option<Declaration<'p>> {
        self.file
            .with_checker(|_| self.native.declaration())
            .map(|native| {
                self.file
                    .node_view(native)
                    .expect("signature declarations retain a parent chain into this capture checker's registered program sources")
            })
    }
    fn parameter(self, native: P<NativeSymbol>, rest: bool) -> Parameter<'p> {
        let symbol = Symbol::new(native, self.file);
        let declarations: Vec<_> = symbol.declarations().collect();
        let has_initializer = declarations.iter().any(|d| d.attributes().has_initializer);
        let optional = symbol.classification().optional
            || declarations.iter().any(|d| d.attributes().optional);
        Parameter {
            symbol,
            name: symbol.name(),
            ty: symbol.ty(),
            declarations,
            optional,
            has_initializer,
            rest,
        }
    }
    #[must_use]
    pub fn parameters(self) -> Vec<Parameter<'p>> {
        let (parameters, rest) = self
            .file
            .with_checker(|_| (self.native.parameters(), self.native.has_rest_parameter()));
        parameters
            .iter()
            .enumerate()
            .map(|(index, &native)| self.parameter(native, rest && index + 1 == parameters.len()))
            .collect()
    }
    #[must_use]
    pub fn return_type(self) -> Type<'p> {
        Type {
            native: self
                .file
                .with_checker(|c| c.get_return_type_of_signature(self.native)),
            file: self.file,
        }
    }
    #[must_use]
    pub fn type_parameters(self) -> Vec<Type<'p>> {
        self.file
            .with_checker(|_| self.native.type_parameters())
            .iter()
            .map(|&native| Type {
                native,
                file: self.file,
            })
            .collect()
    }
    #[must_use]
    pub fn this_parameter(self) -> Option<Parameter<'p>> {
        self.file
            .with_checker(|_| self.native.this_parameter())
            .map(|native| {
                let mut parameter = self.parameter(native, false);
                parameter.name = parameter.symbol.name_in(names::NameTable::ThisParameter);
                parameter
            })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Constant<'p> {
    Number(f64),
    String(JsString<'p>),
}
#[derive(Debug, Clone, Copy)]
pub struct TypePredicate<'p> {
    pub asserts: bool,
    pub subject: PredicateSubject<'p>,
    pub narrowed_type: Option<Type<'p>>,
}
#[derive(Debug, Clone, Copy)]
pub enum PredicateSubject<'p> {
    This,
    Parameter {
        name: JsString<'p>,
        index: usize,
    },
    /// A written identifier with no matching parameter (for example TS1225).
    /// Retain the name; ordinary program diagnostics explain the error.
    UnresolvedIdentifier {
        name: JsString<'p>,
    },
}
