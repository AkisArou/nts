//! ECMAScript's early errors about declared names, and about what a class
//! field's initializer may contain, for a JavaScript file TypeScript does not
//! check: plain JS, or a file `checkJs: false` leaves.
//!
//! JavaScript rejects, before anything runs, a program that declares one name
//! twice where a scope allows it once: `{ let f; function f() {} }`, a `var`
//! beside a `let` of its name, a parameter redeclared by its body's `let`, a
//! function declaration as the body of an `if`, a class's private name declared
//! twice, `arguments` or `super()` in a field's initializer. TypeScript checks a
//! plain-JS file but keeps none of these as errors,
//! and an unchecked one not at all. Its codes cannot stand for them: TS2300 and
//! TS2451 are drawn by valid test262 programs too, because TypeScript's binder
//! merges declarations by its own rules, and 52 of the measured negatives draw
//! no code at all. So this pass reads the syntax and applies the
//! specification's rules, listed one per line in [`RULES`]; a new early error
//! of this kind is a row there and a case in the walk.
//!
//! **Why not the binder's scopes.** The binder's symbol tables are
//! TypeScript's: a function in a JavaScript block is bound as a
//! function-scoped variable, and a declaration that conflicts makes a fresh
//! symbol the table never holds. The rules here need the declarations the
//! source wrote, in the scope the specification puts them, so the walk reads
//! the statement lists themselves. It keeps no binding model, only a stack of
//! the names each open scope declares: the walk visits every node once, reads
//! each statement list's lexical names where its scope opens, and looks each
//! `var` up in the scopes between it and its function, as an engine's parser
//! declares one.
//!
//! **Strict mode only.** nts compiles every file as strict mode code, a module
//! or not ([sloppy mode](../../../docs/language/boundaries.md#sloppy-mode) is a
//! recorded boundary), so the rules are the strict ones: two function
//! declarations of one name in a block, a labelled function declaration and
//! a duplicate parameter are errors here, as node reports them in strict code.
//! A sloppy script that relies on Annex B's leniency is refused, as the
//! boundary says. The goal is an input: a file with an `import` or `export` is
//! module code, whose top-level functions and imports are lexical names.

#[cfg(test)]
#[path = "declared_names_test.rs"]
mod tests;

use rustc_hash::FxHashMap;
use tsrs_ast::{Kind, Node, NodeFlags, SourceFile};
use tsrs_core::{P, tspath};

/// A static-semantics rule this pass applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    DuplicateLexical,
    LexicalAndVar,
    ParameterAndLexical,
    DuplicateParameter,
    CatchParameter,
    LoopHead,
    DeclarationAsBody,
    LabelledFunction,
    DuplicatePrivateName,
    InitializerContents,
}

/// The rules, one line each: the rule, its clause in ECMA-262, and the message
/// stem the error prints. A message that names a binding ends with where it
/// was first declared.
pub(crate) const RULES: &[(Rule, &str, &str)] = &[
    (
        Rule::DuplicateLexical,
        "14.2.1 Block, 14.12.1 CaseBlock, 15.2.1 FunctionBody, 15.7.1 ClassStaticBlockBody, \
         16.1.1 Script, 16.2.1.1 Module: LexicallyDeclaredNames contains a duplicate",
        "is declared twice in one scope",
    ),
    (
        Rule::LexicalAndVar,
        "same clauses: an element of LexicallyDeclaredNames also occurs in VarDeclaredNames",
        "is declared both with `var` and as a lexical name of one scope",
    ),
    (
        Rule::ParameterAndLexical,
        "15.2.1, 15.3.1, 15.4.1, 15.5.1, 15.6.1, 15.8.1, 15.9.1: an element of the BoundNames of \
         FormalParameters also occurs in the LexicallyDeclaredNames of the body",
        "is both a parameter and a lexical declaration of the function's body",
    ),
    (
        Rule::DuplicateParameter,
        "15.1.1 UniqueFormalParameters, 15.2.1 (strict): the BoundNames of FormalParameters \
         contain a duplicate",
        "is declared twice as a parameter",
    ),
    (
        Rule::CatchParameter,
        "14.15.1 and B.3.4: the BoundNames of CatchParameter contain a duplicate, or occur in \
         the Block's LexicallyDeclaredNames, or in its VarDeclaredNames unless the parameter is \
         a BindingIdentifier",
        "is both the catch parameter and a declaration of its block",
    ),
    (
        Rule::LoopHead,
        "14.7.4.1, 14.7.5.1: the BoundNames of a `let`, `const` or `using` loop head contain a \
         duplicate, or occur in the VarDeclaredNames of the loop's body",
        "is declared by the loop's head and again in the loop",
    ),
    (
        Rule::DeclarationAsBody,
        "14.6, 14.7, 14.11, 14.13 grammar: a Statement is never a Declaration; 14.6.1, 14.7.1.1: \
         IsLabelledFunction of the body is false",
        "a declaration cannot be the body of",
    ),
    (
        Rule::LabelledFunction,
        "14.13.1 (strict; B.3.1 allows it only in sloppy mode): LabelledItem : \
         FunctionDeclaration",
        "a function declaration cannot be labelled",
    ),
    (
        Rule::DuplicatePrivateName,
        "15.7.1 ClassBody: PrivateBoundIdentifiers contains a duplicate, unless the name is used \
         once for a getter and once for a setter, both static or both not",
        "is declared twice as a private name of one class",
    ),
    (
        Rule::InitializerContents,
        "15.7.1 FieldDefinition, ClassStaticBlockBody: ContainsArguments, or Contains SuperCall; \
         an arrow function hides neither, any other function both, and a method's computed name \
         is outside it",
        "cannot be used, outside a nested function, in",
    ),
];

/// The message stem of a rule.
pub(crate) fn stem(rule: Rule) -> &'static str {
    RULES
        .iter()
        .find_map(|&(r, _, stem)| (r == rule).then_some(stem))
        .expect("every rule has a row")
}

/// One early error: the node it is reported at and, for a name declared twice,
/// the node of its first declaration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clash {
    pub rule: Rule,
    pub name: &'static str,
    pub at: P<Node>,
    pub first: Option<P<Node>>,
    /// For [`Rule::DeclarationAsBody`]: the statement whose body it is.
    pub statement: &'static str,
}

/// The early errors of one JavaScript file TypeScript does not check.
pub(crate) fn check(file: P<SourceFile>) -> Vec<Clash> {
    // An ES module: a file with an import or an export, or one its format makes
    // ESM (`.mjs`, a `.js` under `"type": "module"`). TypeScript marks a `.cjs`
    // file a module too, but node runs CommonJS as a function's body, where a
    // top-level function is var-scoped, as in a script.
    let module = file.external_module_indicator().is_some()
        && !tspath::file_extension_is(file.file_name(), ".cjs");
    let statements = file.statements().nodes();
    let mut walk = Walk {
        clashes: Vec::new(),
        scopes: Vec::new(),
    };
    walk.enter(
        statements.iter().copied(),
        if module { Body::Module } else { Body::Function },
        &[],
        false,
    );
    for &statement in statements {
        walk.visit(statement);
    }
    walk.clashes
}

/// What a statement list is the body of, which decides where its function
/// declarations belong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
    /// A block or a case block: its function declarations are lexical.
    Block,
    /// A script, a function's body or a class static block: its top-level
    /// function declarations are `var` names.
    Function,
    /// Module code: its top-level functions and its imports are lexical.
    Module,
}

/// A bound name and the identifier that binds it.
type Bound = (&'static str, P<Node>);

/// What a scope on the walk's stack holds names for, which decides what a
/// `var` of one of its names breaks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// The lexical names of a statement list. A `var` stops at a function's.
    Lexical(Body),
    /// A catch clause's parameter; `simple` when it is one identifier.
    Catch { simple: bool },
    /// A `let`, `const` or `using` loop head.
    LoopHead,
}

struct Scope {
    holds: Holds,
    names: FxHashMap<&'static str, P<Node>>,
}

/// One walk over the file. Each statement list's lexical names are read once,
/// where its scope is entered; each `var` is looked up in the scopes between it
/// and its function, as an engine's parser declares it.
struct Walk {
    clashes: Vec<Clash>,
    scopes: Vec<Scope>,
}

impl Walk {
    fn report(&mut self, rule: Rule, name: &'static str, a: P<Node>, b: P<Node>) {
        // The later of the two is the error; the earlier is the first declaration.
        let (first, at) = if position(a) <= position(b) {
            (a, b)
        } else {
            (b, a)
        };
        self.clashes.push(Clash {
            rule,
            name,
            at,
            first: Some(first),
            statement: "",
        });
    }

    fn misplaced(&mut self, rule: Rule, at: P<Node>, statement: &'static str) {
        self.clashes.push(Clash {
            rule,
            name: "",
            at,
            first: None,
            statement,
        });
    }

    /// A class's private names, each declared once: only a getter and a setter
    /// may share one, both static or both not.
    fn private_names(&mut self, class: P<Node>) {
        // The first declaration of each name, whether it is a lone accessor
        // (its kind) a later one may pair with, and whether it is static.
        let mut seen: FxHashMap<&'static str, (P<Node>, Option<Kind>, bool)> = FxHashMap::default();
        for &member in class.members() {
            // A bare `#` is a name the scanner could not read, such as one
            // starting with a character newer than its Unicode tables: the
            // parse reports it, and it has no name to clash with another.
            let Some(name) = tsrs_ast::get_name_of_declaration(member)
                .filter(|name| name.kind() == Kind::PrivateIdentifier && name.text() != "#")
            else {
                continue;
            };
            let accessor = matches!(member.kind(), Kind::GetAccessor | Kind::SetAccessor)
                .then(|| member.kind());
            let is_static = tsrs_ast::has_static_modifier(member);
            let Some(first) = seen.get_mut(name.text()) else {
                seen.insert(name.text(), (name, accessor, is_static));
                continue;
            };
            let pairs =
                matches!((first.1, accessor), (Some(a), Some(b)) if a != b) && first.2 == is_static;
            if pairs {
                // Paired: nothing else may take the name.
                first.1 = None;
            } else {
                let first = first.0;
                self.report(Rule::DuplicatePrivateName, name.text(), first, name);
            }
        }
    }

    /// `arguments` or a `super()` call: an error where the nearest function
    /// around it is a class field's initializer or a static block, as
    /// `ContainsArguments` and `Contains SuperCall` look through arrows and stop
    /// at any other function. Rare, so each one walks up to find its owner.
    fn initializer_contents(&mut self, node: P<Node>, what: &'static str) {
        let mut child = node;
        while let Some(owner) = child.parent() {
            let place = match owner.kind() {
                Kind::PropertyDeclaration if owner.initializer() == Some(child) => {
                    "a class field's initializer"
                }
                Kind::ClassStaticBlockDeclaration => "a class static block",
                // A function's own `arguments` and `super`, except in its
                // computed name, which is evaluated around it.
                Kind::FunctionDeclaration
                | Kind::FunctionExpression
                | Kind::MethodDeclaration
                | Kind::GetAccessor
                | Kind::SetAccessor
                | Kind::Constructor
                    if owner.name() != Some(child) =>
                {
                    return;
                }
                _ => {
                    child = owner;
                    continue;
                }
            };
            self.clashes.push(Clash {
                rule: Rule::InitializerContents,
                name: what,
                at: node,
                first: None,
                statement: place,
            });
            return;
        }
    }

    /// Names bound once each: a second binding of one is reported under `rule`.
    fn unique(&mut self, bound: &[Bound], rule: Rule) -> FxHashMap<&'static str, P<Node>> {
        let mut names = FxHashMap::default();
        for &(name, node) in bound {
            if let Some(&first) = names.get(name) {
                self.report(rule, name, first, node);
            } else {
                names.insert(name, node);
            }
        }
        names
    }

    /// Enters the scope of a statement list: its lexical names against each
    /// other, the function's parameters, an enclosing catch parameter and,
    /// at a function's top level, its function declarations.
    fn enter(
        &mut self,
        statements: impl Iterator<Item = P<Node>> + Clone,
        body: Body,
        parameters: &[Bound],
        catch_block: bool,
    ) {
        let mut lexical = Vec::new();
        for statement in statements.clone() {
            lexical_names(statement, body, &mut lexical);
        }
        let names = self.unique(&lexical, Rule::DuplicateLexical);
        for &(name, parameter) in parameters {
            if let Some(&node) = names.get(name) {
                self.report(Rule::ParameterAndLexical, name, parameter, node);
            }
        }
        if catch_block
            && let Some(Scope {
                holds: Holds::Catch { .. },
                names: parameter,
            }) = self.scopes.last()
        {
            let clashes: Vec<_> = lexical
                .iter()
                .filter_map(|&(name, node)| parameter.get(name).map(|&first| (name, first, node)))
                .collect();
            for (name, first, node) in clashes {
                self.report(Rule::CatchParameter, name, first, node);
            }
        }
        if body == Body::Function {
            // TopLevelVarDeclaredNames: a function declared at the top level.
            for statement in statements {
                let mut function = Vec::new();
                if statement.kind() == Kind::FunctionDeclaration {
                    declared_name(statement, &mut function);
                }
                for (name, node) in function {
                    if let Some(&lexical) = names.get(name) {
                        self.report(Rule::LexicalAndVar, name, lexical, node);
                    }
                }
            }
        }
        self.scopes.push(Scope {
            holds: Holds::Lexical(body),
            names,
        });
    }

    /// A `var` of `name`: the lexical names, loop heads and catch parameters
    /// between it and its function.
    fn declare_var(&mut self, name: &'static str, node: P<Node>) {
        let mut found = Vec::new();
        for scope in self.scopes.iter().rev() {
            let earlier = scope.names.get(name).copied();
            match scope.holds {
                Holds::Lexical(body) => {
                    if let Some(lexical) = earlier {
                        found.push((Rule::LexicalAndVar, lexical));
                    }
                    if body != Body::Block {
                        break;
                    }
                }
                // B.3.4: a `var` may redeclare a catch parameter that is an identifier.
                Holds::Catch { simple } => {
                    if let Some(parameter) = earlier.filter(|_| !simple) {
                        found.push((Rule::CatchParameter, parameter));
                    }
                }
                Holds::LoopHead => {
                    if let Some(head) = earlier {
                        found.push((Rule::LoopHead, head));
                    }
                }
            }
        }
        for (rule, earlier) in found {
            self.report(rule, name, earlier, node);
        }
    }

    fn visit(&mut self, node: P<Node>) {
        let depth = self.scopes.len();
        match node.kind() {
            Kind::Block => {
                if !is_body_block(node) {
                    let catch_block = node
                        .parent()
                        .is_some_and(|parent| parent.kind() == Kind::CatchClause);
                    self.enter(
                        node.statements().iter().copied(),
                        Body::Block,
                        &[],
                        catch_block,
                    );
                }
            }
            Kind::CaseBlock => {
                let clauses = node.as_case_block().clauses.nodes();
                self.enter(
                    clauses
                        .iter()
                        .flat_map(|clause| clause.statements())
                        .copied(),
                    Body::Block,
                    &[],
                    false,
                );
            }
            Kind::FunctionDeclaration
            | Kind::FunctionExpression
            | Kind::ArrowFunction
            | Kind::MethodDeclaration
            | Kind::GetAccessor
            | Kind::SetAccessor
            | Kind::Constructor => self.function(node),
            Kind::ClassDeclaration | Kind::ClassExpression => self.private_names(node),
            Kind::Identifier if node.text() == "arguments" && is_reference(node) => {
                self.initializer_contents(node, "arguments");
            }
            Kind::CallExpression
                if node
                    .expression()
                    .is_some_and(|callee| callee.kind() == Kind::SuperKeyword) =>
            {
                self.initializer_contents(node, "super()");
            }
            Kind::ClassStaticBlockDeclaration => {
                let body = node.as_class_static_block_declaration().body;
                self.enter(
                    body.statements().iter().copied(),
                    Body::Function,
                    &[],
                    false,
                );
            }
            Kind::CatchClause => {
                if let Some(declaration) = node.as_catch_clause().variable_declaration {
                    let name = declaration.as_variable_declaration().name;
                    let mut parameter = Vec::new();
                    bound_names(name, &mut parameter);
                    let names = self.unique(&parameter, Rule::CatchParameter);
                    self.scopes.push(Scope {
                        holds: Holds::Catch {
                            simple: name.kind() == Kind::Identifier,
                        },
                        names,
                    });
                }
            }
            Kind::VariableDeclarationList => {
                if !is_lexical_list(node) {
                    let mut names = Vec::new();
                    for &declaration in node.as_variable_declaration_list().declarations.nodes() {
                        bound_names(declaration.as_variable_declaration().name, &mut names);
                    }
                    for (name, identifier) in names {
                        self.declare_var(name, identifier);
                    }
                }
            }
            _ => self.statement_bodies(node),
        }
        node.for_each_child(&mut |child| {
            self.visit(child);
            false
        });
        self.scopes.truncate(depth);
    }

    /// The statements whose body is one statement, which may not be a
    /// declaration, and the heads of the loops among them.
    fn statement_bodies(&mut self, node: P<Node>) {
        match node.kind() {
            Kind::ForStatement => {
                self.loop_head(node.as_for_statement().initializer);
                self.body_of(node.statement(), "a `for` statement");
            }
            Kind::ForInStatement | Kind::ForOfStatement => {
                let walk = node.as_for_in_or_of_statement();
                self.loop_head(Some(walk.initializer));
                self.body_of(
                    walk.statement,
                    if node.kind() == Kind::ForInStatement {
                        "a `for-in` statement"
                    } else {
                        "a `for-of` statement"
                    },
                );
            }
            Kind::IfStatement => {
                let if_statement = node.as_if_statement();
                self.body_of(if_statement.then_statement, "an `if` statement");
                if let Some(otherwise) = if_statement.else_statement {
                    self.body_of(otherwise, "an `else` clause");
                }
            }
            Kind::WhileStatement => self.body_of(node.statement(), "a `while` statement"),
            Kind::DoStatement => self.body_of(node.statement(), "a `do` statement"),
            Kind::WithStatement => self.body_of(node.statement(), "a `with` statement"),
            Kind::LabeledStatement => {
                let item = node.as_labeled_statement().statement;
                if item.kind() == Kind::FunctionDeclaration {
                    self.misplaced(Rule::LabelledFunction, item, "");
                } else {
                    self.body_of(item, "a labelled statement");
                }
            }
            _ => {}
        }
    }

    /// A function's parameters, against each other and its body's lexical
    /// names; its body is a new `var` scope.
    fn function(&mut self, node: P<Node>) {
        let mut parameters = Vec::new();
        for &parameter in node.parameters() {
            bound_names(parameter.as_parameter_declaration().name, &mut parameters);
        }
        self.unique(&parameters, Rule::DuplicateParameter);
        match node.body() {
            Some(body) if body.kind() == Kind::Block => {
                self.enter(
                    body.statements().iter().copied(),
                    Body::Function,
                    &parameters,
                    false,
                );
            }
            // A concise arrow body declares nothing, but its `var` scope is its own.
            _ => self.scopes.push(Scope {
                holds: Holds::Lexical(Body::Function),
                names: FxHashMap::default(),
            }),
        }
    }

    /// A `let`, `const` or `using` loop head: its names against each other,
    /// and a scope the loop's `var` names are checked against.
    fn loop_head(&mut self, initializer: Option<P<Node>>) {
        let Some(list) = initializer.filter(|list| is_lexical_list(*list)) else {
            return;
        };
        let mut bound = Vec::new();
        for &declaration in list.as_variable_declaration_list().declarations.nodes() {
            bound_names(declaration.as_variable_declaration().name, &mut bound);
        }
        let names = self.unique(&bound, Rule::LoopHead);
        self.scopes.push(Scope {
            holds: Holds::LoopHead,
            names,
        });
    }

    /// A statement's body that the grammar allows only as a Statement.
    fn body_of(&mut self, body: P<Node>, statement: &'static str) {
        let declaration = match body.kind() {
            Kind::FunctionDeclaration | Kind::ClassDeclaration => true,
            Kind::VariableStatement => {
                is_lexical_list(body.as_variable_statement().declaration_list)
            }
            _ => false,
        };
        if declaration {
            self.misplaced(Rule::DeclarationAsBody, body, statement);
        }
    }
}

/// Whether an identifier is an `IdentifierReference`: not a property's or a
/// member's name, not a declaration's own name, not a label. A shorthand
/// property `{ arguments }` is both a name and a reference.
fn is_reference(identifier: P<Node>) -> bool {
    let Some(parent) = identifier.parent() else {
        return false;
    };
    match parent.kind() {
        Kind::ShorthandPropertyAssignment => true,
        Kind::LabeledStatement | Kind::BreakStatement | Kind::ContinueStatement => false,
        _ => {
            !tsrs_ast::is_identifier_name(identifier) && !tsrs_ast::is_declaration_name(identifier)
        }
    }
}

/// The byte where a node's own text starts, after its leading trivia.
pub(crate) fn position(node: P<Node>) -> u32 {
    node.loc().source_pos().unwrap_or(0)
}

/// A function's or static block's own body, whose rules its owner applies.
fn is_body_block(block: P<Node>) -> bool {
    block.parent().is_some_and(|parent| {
        tsrs_ast::is_function_like(parent) || parent.kind() == Kind::ClassStaticBlockDeclaration
    })
}

fn is_lexical_list(list: P<Node>) -> bool {
    list.kind() == Kind::VariableDeclarationList && list.flags().intersects(NodeFlags::BlockScoped)
}

/// The identifiers a binding name or pattern binds.
fn bound_names(name: P<Node>, out: &mut Vec<Bound>) {
    match name.kind() {
        Kind::Identifier => out.push((name.text(), name)),
        Kind::ObjectBindingPattern | Kind::ArrayBindingPattern => {
            for &element in name.as_binding_pattern().elements.nodes() {
                if element.kind() == Kind::BindingElement
                    && let Some(inner) = element.as_binding_element().name
                {
                    bound_names(inner, out);
                }
            }
        }
        _ => {}
    }
}

/// `LexicallyDeclaredNames` of one statement of a list that is the given body.
fn lexical_names(statement: P<Node>, body: Body, out: &mut Vec<Bound>) {
    match statement.kind() {
        Kind::VariableStatement => {
            let list = statement.as_variable_statement().declaration_list;
            if is_lexical_list(list) {
                for &declaration in list.as_variable_declaration_list().declarations.nodes() {
                    bound_names(declaration.as_variable_declaration().name, out);
                }
            }
        }
        Kind::ClassDeclaration => declared_name(statement, out),
        Kind::FunctionDeclaration if body != Body::Function => declared_name(statement, out),
        Kind::ImportDeclaration if body == Body::Module => {
            let Some(clause) = statement.as_import_declaration().import_clause else {
                return;
            };
            let clause_data = clause.as_import_clause();
            if let Some(name) = clause_data.name {
                bound_names(name, out);
            }
            match clause_data.named_bindings {
                Some(bindings) if bindings.kind() == Kind::NamespaceImport => {
                    declared_name(bindings, out);
                }
                Some(bindings) if bindings.kind() == Kind::NamedImports => {
                    for &specifier in bindings.as_named_imports().elements.nodes() {
                        declared_name(specifier, out);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn declared_name(declaration: P<Node>, out: &mut Vec<Bound>) {
    if let Some(name) = tsrs_ast::get_name_of_declaration(declaration)
        && name.kind() == Kind::Identifier
    {
        out.push((name.text(), name));
    }
}
