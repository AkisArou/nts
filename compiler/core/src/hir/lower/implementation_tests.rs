//! Controls for the sibling relation used to resolve overload implementations.
//!
//! The native sibling cases reproduce the quadratic lowering walk without GIR.
//! The explicit answer controls protect the relation while its lookup changes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::{
    DeclarationModifiers, NodeData, NodeId, NodeKind, NodeRecord, Origin, SemanticSnapshot, syntax,
};

use super::FuncBuilder;

// The shared CallSignature kind, unnamed in the shared syntax table.
const CALL_SIGNATURE: u16 = 180;

// Keep the original scan as an independent oracle when production switches
// to an index. In particular, do not borrow cached names or body answers.
fn old_scan(probe: &FuncBuilder<'_>, callee: NodeId) -> NodeId {
    let has_body = |node: NodeId| {
        probe
            .children(node)
            .into_iter()
            .any(|child| probe.kind_of(child) == Some(syntax::BLOCK))
    };
    if has_body(callee) {
        return callee;
    }
    let named = |node: NodeId| {
        if probe.kind_of(node) == Some(syntax::CONSTRUCTOR) {
            return Some(super::CONSTRUCTOR_KEY.to_owned());
        }
        probe
            .children(node)
            .into_iter()
            .find(|child| probe.kind_of(*child) == Some(syntax::IDENTIFIER))
            .and_then(|child| {
                probe
                    .node(child)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map(str::to_owned)
            })
    };
    let (Some(parent), Some(name)) = (probe.syntactic_parent(callee), named(callee)) else {
        return callee;
    };
    probe
        .children(parent)
        .into_iter()
        .find(|sibling| {
            *sibling != callee
                && has_body(*sibling)
                && named(*sibling).as_deref() == Some(name.as_str())
        })
        .unwrap_or(callee)
}

fn node(snapshot: &mut SemanticSnapshot, kind: NodeKind, parent: Option<NodeId>) -> NodeId {
    let id = NodeId(u32::try_from(snapshot.nodes.len()).unwrap());
    snapshot.nodes.push(NodeRecord {
        kind,
        origin: Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 0),
        }),
        parent,
        children: Vec::new(),
        symbol: None,
        flags: 0,
        modifiers: DeclarationModifiers::default(),
        native: None,
        data: NodeData::Children {
            present: 0,
            small: 0,
        },
        text: None,
    });
    if let Some(parent) = parent {
        snapshot.nodes[parent.0 as usize].children.push(id);
    }
    id
}

fn scope(snapshot: &mut SemanticSnapshot) -> NodeId {
    let block = node(snapshot, NodeKind::Syntax(syntax::MODULE_DECLARATION), None);
    node(snapshot, NodeKind::List, Some(block))
}

fn declaration(
    snapshot: &mut SemanticSnapshot,
    parent: NodeId,
    kind: u16,
    name: Option<&str>,
    body: bool,
) -> NodeId {
    let id = node(snapshot, NodeKind::Syntax(kind), Some(parent));
    if let Some(name) = name {
        let ident = node(snapshot, NodeKind::Syntax(syntax::IDENTIFIER), Some(id));
        snapshot.nodes[ident.0 as usize].text = Some(name.into());
    }
    if body {
        node(snapshot, NodeKind::Syntax(syntax::BLOCK), Some(id));
    }
    id
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one snapshot discriminates sibling order, constructors, and nested lists"
)]
fn implementation_answers_keep_sibling_order_and_native_controls() {
    let mut snapshot = SemanticSnapshot::default();
    let members = scope(&mut snapshot);
    let signature = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("pick"),
        false,
    );
    let first = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("pick"),
        true,
    );
    let second = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("pick"),
        true,
    );
    let native = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("external"),
        false,
    );
    let ctor_signature = declaration(&mut snapshot, members, syntax::CONSTRUCTOR, None, false);
    let ctor_body = declaration(&mut snapshot, members, syntax::CONSTRUCTOR, None, true);
    let other_members = scope(&mut snapshot);
    let outside = declaration(
        &mut snapshot,
        other_members,
        syntax::FUNCTION_DECLARATION,
        Some("external"),
        true,
    );
    let unnamed = declaration(
        &mut snapshot,
        members,
        syntax::METHOD_DECLARATION,
        None,
        false,
    );
    // The first identifier is decisive even when it has no text. A later
    // identifier must not make this declaration accidentally match `pick`.
    node(
        &mut snapshot,
        NodeKind::Syntax(syntax::IDENTIFIER),
        Some(unnamed),
    );
    let later = node(
        &mut snapshot,
        NodeKind::Syntax(syntax::IDENTIFIER),
        Some(unnamed),
    );
    snapshot.nodes[later.0 as usize].text = Some("pick".into());
    let nested = node(&mut snapshot, NodeKind::List, Some(members));
    let nested_signature = declaration(
        &mut snapshot,
        nested,
        syntax::FUNCTION_DECLARATION,
        Some("nested"),
        false,
    );
    let nested_body = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("nested"),
        true,
    );
    let hidden_signature = declaration(
        &mut snapshot,
        members,
        syntax::FUNCTION_DECLARATION,
        Some("hidden"),
        false,
    );
    declaration(
        &mut snapshot,
        nested,
        syntax::FUNCTION_DECLARATION,
        Some("hidden"),
        true,
    );
    let indexed = super::LoweringSnapshot::new(&snapshot);
    let probe = FuncBuilder::probe(&indexed);
    for (given, expected) in [
        (signature, first),
        (first, first),
        (second, second),
        (native, native),
        (ctor_signature, ctor_body),
        (ctor_body, ctor_body),
        (outside, outside),
        (unnamed, unnamed),
        (nested_signature, nested_body),
        // Syntactic parents skip every List, but children flatten only one.
        (hidden_signature, hidden_signature),
    ] {
        assert_eq!(probe.implementation_of(given), expected, "{given:?}");
    }
    for at in 0..snapshot.nodes.len() {
        let given = NodeId(u32::try_from(at).unwrap());
        assert_eq!(probe.implementation_of(given), old_scan(&probe, given));
    }
}

#[test]
fn every_native_sibling_without_a_body_is_its_own_implementation() {
    for count in [500, 1_000, 2_000] {
        let mut snapshot = SemanticSnapshot::default();
        let members = scope(&mut snapshot);
        let declarations: Vec<_> = (0..count)
            .map(|at| {
                declaration(
                    &mut snapshot,
                    members,
                    syntax::FUNCTION_DECLARATION,
                    Some(&format!("f{at}")),
                    false,
                )
            })
            .collect();
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&indexed);
        for given in declarations {
            assert_eq!(
                probe.implementation_of(given),
                given,
                "N={count}, {given:?}"
            );
            assert_eq!(probe.implementation_of(given), old_scan(&probe, given));
        }
    }
}

/// Run explicitly with `NTS_IMPLEMENTATION_PROJECTS` naming the three measured
/// native-sibling tsconfigs and a Gtk-4.0 tsconfig listing the generated files.
/// It deliberately fails if the requested inputs or the Gtk surface are absent.
#[test]
#[ignore = "full GIR surface: supply NTS_IMPLEMENTATION_PROJECTS"]
fn measured_native_and_gtk_declarations_match_the_old_scan() {
    use nts_frontend_ts::Frontend;

    let configs = std::env::var_os("NTS_IMPLEMENTATION_PROJECTS")
        .expect("NTS_IMPLEMENTATION_PROJECTS must name the measured projects");
    let mut projects = 0;
    let mut gtk_declarations = 0;
    for config in std::env::split_paths(&configs) {
        let config = camino::Utf8PathBuf::from_path_buf(config).expect("UTF-8 tsconfig path");
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .expect("snapshot must succeed");
        assert!(!snapshot.has_errors(), "{config} must typecheck");
        let has_gtk = snapshot
            .sources
            .iter()
            .any(|source| source.display_path.as_str().contains("/gi-gtk/index.d.ts"));
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&indexed);
        let mut declarations = 0;
        for (at, node) in snapshot.nodes.iter().enumerate() {
            if !matches!(
                node.kind,
                NodeKind::Syntax(
                    syntax::FUNCTION_DECLARATION
                        | syntax::METHOD_DECLARATION
                        | syntax::METHOD_SIGNATURE
                        | syntax::CONSTRUCTOR
                        | syntax::GET_ACCESSOR
                        | syntax::SET_ACCESSOR
                        | CALL_SIGNATURE
                        | syntax::CONSTRUCT_SIGNATURE
                )
            ) {
                continue;
            }
            let given = NodeId(u32::try_from(at).unwrap());
            assert_eq!(
                probe.implementation_of(given),
                old_scan(&probe, given),
                "{config}: {given:?}"
            );
            declarations += 1;
        }
        assert!(declarations > 0, "{config}: no declarations checked");
        if has_gtk {
            gtk_declarations += declarations;
        }
        projects += 1;
        eprintln!("{config}: {declarations} declaration answers equal");
    }
    assert_eq!(projects, 4, "three sibling cases and one Gtk surface");
    assert!(
        gtk_declarations >= 38_416,
        "full Gtk surface must be checked"
    );
}

fn query_symbol(
    snapshot: &mut SemanticSnapshot,
    name: &str,
    flags: nts_semantic_schema::SymbolFlags,
    declaration: NodeId,
) -> nts_semantic_schema::SymbolId {
    let id = nts_semantic_schema::SymbolId(u32::try_from(snapshot.symbols.len()).unwrap());
    snapshot.symbols.push(nts_semantic_schema::SymbolRecord {
        name: name.into(),
        flags,
        builtin: None,
        declarations: vec![declaration],
        declaration_sites: Vec::new(),
        ty: None,
        aliased: None,
        owner: None,
        constructor_value: None,
        library: None,
        value_provenance: None,
    });
    id
}

#[test]
fn a_declared_base_is_found_after_more_than_64_class_children() {
    for members in [8, 80] {
        let mut snapshot = SemanticSnapshot::default();
        let base = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::CLASS_DECLARATION),
            None,
        );
        let symbol = query_symbol(
            &mut snapshot,
            "Base",
            nts_semantic_schema::SymbolFlags::CLASS,
            base,
        );
        let child = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::CLASS_DECLARATION),
            None,
        );
        let heritage = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::HERITAGE_CLAUSE),
            Some(child),
        );
        let applied = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::EXPRESSION_WITH_TYPE_ARGUMENTS),
            Some(heritage),
        );
        let named = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::IDENTIFIER),
            Some(applied),
        );
        snapshot.nodes[named.0 as usize].symbol = Some(symbol);
        for _ in 0..members {
            node(
                &mut snapshot,
                NodeKind::Syntax(syntax::METHOD_DECLARATION),
                Some(child),
            );
        }
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&indexed);
        assert_eq!(
            super::declared_base_class(&snapshot, &probe, child),
            Some(symbol.0),
            "{members} members"
        );
    }
}

#[test]
fn a_const_function_chain_longer_than_eight_hops_keeps_its_body() {
    for hops in [3, 40] {
        let mut snapshot = SemanticSnapshot::default();
        let body = node(
            &mut snapshot,
            NodeKind::Syntax(syntax::FUNCTION_DECLARATION),
            None,
        );
        node(&mut snapshot, NodeKind::Syntax(syntax::BLOCK), Some(body));
        let mut previous = query_symbol(
            &mut snapshot,
            "raises",
            nts_semantic_schema::SymbolFlags::default(),
            body,
        );
        let mut final_initializer = None;
        for at in 0..hops {
            let list = node(
                &mut snapshot,
                NodeKind::Syntax(syntax::VARIABLE_DECLARATION_LIST),
                None,
            );
            snapshot.nodes[list.0 as usize].flags =
                nts_semantic_schema::VariableKind::Const.node_flags();
            let declaration = node(
                &mut snapshot,
                NodeKind::Syntax(syntax::VARIABLE_DECLARATION),
                Some(list),
            );
            let named = node(
                &mut snapshot,
                NodeKind::Syntax(syntax::IDENTIFIER),
                Some(declaration),
            );
            snapshot.nodes[named.0 as usize].text = Some(format!("alias{at}").into());
            let initializer = node(
                &mut snapshot,
                NodeKind::Syntax(syntax::IDENTIFIER),
                Some(declaration),
            );
            snapshot.nodes[initializer.0 as usize].symbol = Some(previous);
            let symbol = query_symbol(
                &mut snapshot,
                &format!("alias{at}"),
                nts_semantic_schema::SymbolFlags::default(),
                declaration,
            );
            snapshot.nodes[named.0 as usize].symbol = Some(symbol);
            previous = symbol;
            final_initializer = Some(initializer);
        }
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&indexed);
        assert_eq!(
            super::function_behind_const(&probe, previous.0),
            Some(body),
            "{hops} hops"
        );
        // A cycle has no terminal function and must complete without recursion.
        snapshot.nodes[final_initializer.unwrap().0 as usize].symbol = Some(previous);
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&indexed);
        assert_eq!(super::function_behind_const(&probe, previous.0), None);
    }
}

#[test]
fn hierarchy_queries_visit_the_full_base_chain() {
    use super::super::member_key::MemberKey;
    use nts_semantic_schema::TypeId;
    for depth in [8, 80] {
        let mut hierarchy = super::Hierarchy::default();
        for child in 1..=depth {
            hierarchy.base.insert(TypeId(child), TypeId(child - 1));
        }
        let member = MemberKey::named("m");
        hierarchy.declares.insert(TypeId(0), vec![member.clone()]);
        hierarchy
            .declares
            .insert(TypeId(depth), vec![member.clone()]);
        hierarchy.constructs.insert(TypeId(0));
        hierarchy.provided_errors.insert(TypeId(0), 0);
        hierarchy
            .slots
            .insert((TypeId(0), member.clone(), false), 7);
        assert!(hierarchy.descends(TypeId(depth), TypeId(0)), "{depth}");
        assert!(hierarchy.descends_from(TypeId(depth), TypeId(0)), "{depth}");
        assert!(hierarchy.is_an_error(TypeId(depth)), "{depth}");
        assert_eq!(
            hierarchy.declaring(TypeId(depth), &member),
            Some(TypeId(depth))
        );
        assert_eq!(
            hierarchy.root_declaring(TypeId(depth), &member),
            Some(TypeId(0))
        );
        assert_eq!(hierarchy.slot_for(TypeId(depth), &member, false), Some(7));
        assert_eq!(hierarchy.constructor(TypeId(depth)), Some(TypeId(0)));
        assert!(!hierarchy.descends(TypeId(0), TypeId(depth)));
        assert_eq!(
            hierarchy.declaring(TypeId(depth), &MemberKey::named("absent")),
            None
        );
        // A malformed cycle visits each distinct node once instead of hanging.
        hierarchy.base.insert(TypeId(0), TypeId(depth));
        assert_eq!(
            hierarchy.ancestors(TypeId(depth)).count(),
            depth as usize + 1
        );
        assert!(!hierarchy.descends(TypeId(depth), TypeId(depth + 1)));
    }
}

#[test]
fn hierarchy_queries_visit_every_inherited_interface() {
    use super::super::member_key::MemberKey;
    use nts_semantic_schema::TypeId;
    for depth in [8, 80] {
        let mut hierarchy = super::Hierarchy::default();
        for child in 1..=depth {
            hierarchy
                .implements
                .insert(TypeId(child), vec![TypeId(child - 1)]);
        }
        hierarchy.faces.extend((0..=depth).map(TypeId));
        let member = MemberKey::named("m");
        hierarchy.declares.insert(TypeId(0), vec![member.clone()]);
        assert!(
            hierarchy.implements_transitively(TypeId(depth), TypeId(0)),
            "{depth}"
        );
        assert!(hierarchy.descends_from(TypeId(depth), TypeId(0)), "{depth}");
        assert_eq!(
            hierarchy.declaring_above(TypeId(depth), &member),
            Some(TypeId(0))
        );
        assert_eq!(
            hierarchy.root_declaring(TypeId(depth), &member),
            Some(TypeId(0))
        );
        assert_eq!(
            hierarchy.interfaces_of(TypeId(depth)),
            (0..depth).map(TypeId).collect::<Vec<_>>()
        );
        hierarchy.implements.insert(TypeId(0), vec![TypeId(depth)]);
        assert_eq!(
            hierarchy.interfaces_of(TypeId(depth)).len(),
            depth as usize + 1
        );
        assert!(!hierarchy.implements_transitively(TypeId(depth), TypeId(depth + 1)));
    }
}

#[test]
fn constructorless_initialization_keeps_every_ancestor() {
    use nts_semantic_schema::TypeId;
    let snapshot = SemanticSnapshot::default();
    let indexed = super::LoweringSnapshot::new(&snapshot);
    let mut hierarchy = super::Hierarchy::default();
    for child in 1..=80 {
        hierarchy.base.insert(TypeId(child), TypeId(child - 1));
    }
    let mut probe = FuncBuilder::probe(&indexed);
    probe.hierarchy = &hierarchy;
    for depth in [8, 80] {
        assert_eq!(
            probe.initialisers_this_site_owes(TypeId(depth), None),
            (0..=depth).map(TypeId).collect::<Vec<_>>()
        );
        assert_eq!(
            probe.initialisers_this_site_owes(TypeId(depth), Some(TypeId(0))),
            (1..=depth).map(TypeId).collect::<Vec<_>>()
        );
        assert!(probe.extends(TypeId(depth), TypeId(0)));
    }
}

fn snapshot_class_project(
    name: &str,
    source: &str,
) -> crate::scratch::ScratchValue<SemanticSnapshot> {
    let dir = crate::scratch::ScratchDir::in_target(name);
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"files":["main.ts"],"compilerOptions":{"target":"ES2022","strict":true}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), source).unwrap();
    let semantic = nts_frontend_ts::Frontend::new(dir.as_path())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!semantic.has_errors(), "{:?}", semantic.diagnostics);
    dir.map(|_| semantic)
}

#[test]
fn super_through_an_implicit_middle_reaches_the_authored_raiser() {
    let semantic = snapshot_class_project(
        "implicit-super-raising",
        "class Base { constructor(n: number) { if (n < 0) throw n; } }
         class Middle extends Base { value = 1; }
         const Parent: new (n: number) => Middle = Middle;
         class Leaf extends Parent { constructor(n: number) { super(n); } }
         export function make(n: number): number { return new Leaf(n).value; }
         export function catchLeaf(n: number): number {
             try { return new Leaf(n).value; } catch { return -1; }
         }",
    );
    let snapshot = super::LoweringSnapshot::new(&semantic);
    let foreign = crate::hir::runtime::ForeignTable::default();
    let (qualified, _) = super::qualified_names(&snapshot);
    let hierarchy = super::collect_hierarchy(&snapshot, &foreign, &[], &qualified);
    let mut probe = FuncBuilder::probe(&snapshot);
    probe.hierarchy = &hierarchy;
    let throwing = super::throwing_symbols(&snapshot, &probe);
    for name in ["Base", "Middle", "Leaf", "make"] {
        let symbol = snapshot
            .symbols
            .iter()
            .position(|record| record.name.public_name() == Some(name))
            .unwrap();
        assert!(
            throwing.any.contains(&u32::try_from(symbol).unwrap()),
            "{name} can raise"
        );
    }
    let super_call = super_constructor_call(&probe);
    let constructor =
        super::raising_copies::a_raising_callee_of(&snapshot, &probe, super_call).unwrap();
    let owner = probe.enclosing_class(constructor).unwrap();
    assert_eq!(probe.class_name(owner).as_deref(), Some("Base"));

    let lowered = super::lower(&semantic);
    let leaf = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "Leaf#constructor@raises")
        .expect("Leaf must have a raising constructor");
    assert!(calls_directly(leaf, "Base#constructor@raises"));

    // Drop the offered copy from the verifier's view of this authored call.
    // The presence of an implicit middle does not exempt the call to Base.
    probe.raises = true;
    probe.throwing = &throwing.any;
    let refusal = refusal_for_unchecked_call(&probe, super_call);
    assert!(refusal.message.contains("Base#constructor"));
}

#[test]
fn super_without_an_authored_ancestor_carries_a_throwing_initializer() {
    let semantic = snapshot_class_project(
        "constructorless-super-raising",
        "let input = 0;
         function read(n: number): number {
             if (n < 0) throw new RangeError('negative');
             return n + 1;
         }
         class Root { value = read(input); }
         class Middle extends Root {}
         class Leaf extends Middle { constructor() { super(); } }
         export function make(n: number): number {
             input = n;
             try { return new Leaf().value; } catch { return 100; }
         }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.funcs.iter().any(|func| func.name == "make"),
        "{:?}",
        lowered.program.uncompiled
    );
    let leaf = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "Leaf#constructor@raises")
        .expect("Leaf must have a raising constructor");
    assert!(calls_directly(leaf, "read@raises"));

    let snapshot = super::LoweringSnapshot::new(&semantic);
    let (qualified, _) = super::qualified_names(&snapshot);
    let hierarchy = super::collect_hierarchy(
        &snapshot,
        &crate::hir::runtime::ForeignTable::default(),
        &[],
        &qualified,
    );
    let mut probe = FuncBuilder::probe(&snapshot);
    probe.hierarchy = &hierarchy;
    let throwing = super::throwing_symbols(&snapshot, &probe);
    probe.raises = true;
    probe.throwing = &throwing.any;
    probe
        .a_raising_body_carries_this_call(super_constructor_call(&probe))
        .unwrap();
    let read = snapshot
        .call_targets
        .keys()
        .copied()
        .find(|call| {
            super::raising_copies::a_raising_callee_of(&snapshot, &probe, *call)
                .and_then(|callee| probe.declared_name(callee))
                .as_deref()
                == Some("read")
        })
        .unwrap();
    refusal_for_unchecked_call(&probe, read);
}

fn super_constructor_call(probe: &FuncBuilder) -> NodeId {
    probe
        .snapshot
        .call_targets
        .keys()
        .copied()
        .find(|at| {
            probe
                .invocation(*at)
                .is_some_and(|call| probe.kind_of(call.callee) == Some(syntax::SUPER_KEYWORD))
        })
        .unwrap()
}

fn refusal_for_unchecked_call(probe: &FuncBuilder, call: NodeId) -> super::Diagnostic {
    let refusal = probe.a_raising_body_carries_this_call(call).unwrap_err();
    assert_eq!(refusal.code, "NTS1001");
    assert_eq!(refusal.primary, probe.location(call));
    assert!(refusal.message.contains("callee cannot carry one"));
    refusal
}

#[test]
fn super_in_an_arrow_uses_the_field_initializers_home() {
    let semantic = snapshot_class_project(
        "arrow-super-in-field",
        "class Base {
             constructor(public value: number) {}
             score(n: number): number { return this.value + n; }
         }
         class Middle extends Base {
             valueFromSuper = (() => super.score(this.value))();
             override score(n: number): number { return 100 + this.value + n; }
         }
         class Leaf extends Middle {
             constructor(n: number) { super(n); }
         }
         export function make(n: number): number { return new Leaf(n).valueFromSuper; }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.funcs.iter().any(|func| func.name == "make"),
        "{:?}",
        lowered.program.uncompiled
    );
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| calls_directly(func, "Base#score")),
        "{:?}",
        lowered.program.uncompiled
    );
}

#[test]
fn super_in_a_nested_class_expression_uses_the_inner_home() {
    let semantic = snapshot_class_project(
        "nested-class-expression-super",
        "class OuterBase { score(n: number): number { return 100 + n; } }
         class InnerBase { score(n: number): number { return 3 + n; } }
         class Outer extends OuterBase {
             override score(n: number): number {
                 const Inner = class Local extends InnerBase {
                     override score(n: number): number { return super.score(n); }
                 };
                 return new Inner().score(n);
             }
         }
         export function make(n: number): number { return new Outer().score(n); }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.funcs.iter().any(|func| func.name == "make"),
        "{:?}",
        lowered.program.uncompiled
    );
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| calls_directly(func, "InnerBase#score")),
        "{:?}",
        lowered.program.uncompiled
    );
}

/// The receiver argument of every direct call to `target` in `func`.
fn direct_call_receivers<'a>(func: &'a super::Func, target: &str) -> Vec<&'a super::OpKind> {
    func.values
        .iter()
        .filter_map(|op| match &op.kind {
            super::OpKind::Call {
                callee: super::Callee::Direct(name),
                args,
                ..
            } if name == target => args
                .first()
                .map(|receiver| &func.values[receiver.0 as usize].kind),
            _ => None,
        })
        .collect()
}

/// Whether every direct call to `target` in the program's closure bodies takes
/// the captured receiver (a field of the closure, its parameter 0), never the
/// closure parameter itself -- and there is at least one such call.
fn closures_call_with_the_captured_receiver(program: &crate::hir::Program, target: &str) -> bool {
    let receivers: Vec<_> = program
        .funcs
        .iter()
        .filter(|func| func.name.starts_with("Closure"))
        .flat_map(|func| {
            direct_call_receivers(func, target)
                .into_iter()
                .map(move |kind| (func, kind))
        })
        .collect();
    !receivers.is_empty()
        && receivers.iter().all(|(func, kind)| {
            matches!(kind, super::OpKind::FieldGet { object, .. }
                if matches!(func.values[object.0 as usize].kind, super::OpKind::Param(0)))
        })
}

#[test]
fn super_in_an_arrow_takes_the_captured_receiver() {
    let semantic = snapshot_class_project(
        "arrow-super-receiver",
        "class Base {
             written = 0;
             constructor(public value: number) {}
             score(n: number): number { return this.value + n; }
             get amount(): number { return 2 * this.value; }
             set amount(v: number) { this.written = v; }
         }
         class Child extends Base {
             override score(n: number): number { return 100 + n; }
             method(): number { return (() => super.score(3))(); }
             getter(): number { return (() => (() => super.amount)())(); }
             setter(v: number): number { (() => { super.amount = v; })(); return this.written; }
         }
         export function method(n: number): number { return new Child(n).method(); }
         export function getter(n: number): number { return new Child(n).getter(); }
         export function setter(n: number): number { return new Child(n).setter(n); }",
    );
    let lowered = super::lower(&semantic);
    for export in ["method", "getter", "setter"] {
        assert!(
            lowered.program.funcs.iter().any(|func| func.name == export),
            "{export}: {:?}",
            lowered.program.uncompiled
        );
    }
    for target in ["Base#score", "Base#get amount", "Base#set amount"] {
        assert!(
            closures_call_with_the_captured_receiver(&lowered.program, target),
            "{target}"
        );
    }
}

#[test]
fn super_in_an_arrow_before_the_super_statement_is_refused() {
    let semantic = snapshot_class_project(
        "arrow-super-before-super-call",
        "class Base {
             constructor(public value: number) {}
             score(n: number): number { return this.value + n; }
         }
         class Before extends Base {
             result: number;
             constructor(n: number) {
                 const read = () => super.score(3);
                 super(n);
                 this.result = read();
             }
         }
         class After extends Base {
             result: number;
             constructor(n: number) {
                 super(n);
                 const read = () => super.score(3);
                 this.result = read();
             }
         }
         export function before(n: number): number { return new Before(n).result; }
         export function after(n: number): number { return new After(n).result; }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| func.name == "after"),
        "{:?}",
        lowered.program.uncompiled
    );
    // Only the arrow `Before` creates ahead of its `super(...)` is refused;
    // the callers' cascade comes later, from the call graph.
    let refused: Vec<_> = lowered
        .program
        .uncompiled
        .iter()
        .filter(|refused| {
            refused
                .reason
                .contains(super::receiver_binding::SUPER_IN_AN_ARROW_BEFORE_SUPER_CALL)
        })
        .collect();
    assert_eq!(refused.len(), 1, "{:?}", lowered.program.uncompiled);
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .all(|func| func.name != refused[0].name),
        "{refused:?}"
    );
}

fn calls_directly(func: &super::Func, target: &str) -> bool {
    func.values.iter().any(|op| {
        matches!(&op.kind, super::OpKind::Call { callee: super::Callee::Direct(name), .. } if name == target)
    })
}

#[test]
fn super_field_accessors_carry_only_the_selected_raises() {
    let semantic = snapshot_class_project(
        "super-field-accessor-raises",
        "class Base {
             written = 0;
             constructor(public n: number) {}
             get x(): number { if (this.n < 0) throw this.n; return this.n; }
             set x(v: number) { this.written = v; }
             get y(): number { return this.written; }
             set y(v: number) { if (v < 0) throw v; this.written = v; }
         }
         class Middle extends Base { read = super.x; write = (super.y = this.n); }
         class Leaf extends Middle { constructor(n: number) { super(n); } }
         export function make(n: number): number {
             try { return new Leaf(n).written; } catch { return 100; }
         }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.uncompiled.is_empty(),
        "{:?}",
        lowered.program.uncompiled
    );
    let leaf = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "Leaf#constructor@raises")
        .expect("Leaf must have a raising constructor");
    for (raising, ordinary) in [
        ("Base#get x@raises", "Base#get x"),
        ("Base#set y@raises", "Base#set y"),
    ] {
        assert!(calls_directly(leaf, raising), "{raising}");
        assert!(!calls_directly(leaf, ordinary), "{ordinary}");
        assert!(
            leaf.blocks.iter().any(|block| {
                block.ops.iter().enumerate().any(|(index, &op)| {
                    matches!(&leaf.value(op).kind, super::OpKind::Call {
                    callee: super::Callee::Direct(name), ..
                } if name == raising)
                        && super::raising_calls::raise_test(
                            leaf,
                            &block.ops[index..],
                            &block.terminator,
                        )
                        .is_some()
                })
            }),
            "{raising} must test for a raise before using its result"
        );
    }

    let snapshot = super::LoweringSnapshot::new(&semantic);
    let foreign = crate::hir::runtime::ForeignTable::default();
    let (qualified, _) = super::qualified_names(&snapshot);
    let hierarchy = super::collect_hierarchy(&snapshot, &foreign, &[], &qualified);
    let mut probe = FuncBuilder::probe(&snapshot);
    probe.hierarchy = &hierarchy;
    let throwing = super::throwing_symbols(&snapshot, &probe);
    probe.throwing = &throwing.any;
    let mut refusals = Vec::new();
    for index in 0..snapshot.nodes.len() {
        let at = NodeId(u32::try_from(index).unwrap());
        let mut handled = Vec::new();
        if !probe.super_accessor_declarations(at).is_empty() {
            let (_, refusal) = probe
                .check_call_within(at, &mut handled, &mut None)
                .unwrap();
            refusals.push(refusal);
        }
    }
    refusals.sort();
    assert_eq!(
        refusals,
        [
            "`Base#get x` has no raising copy",
            "`Base#set y` has no raising copy"
        ]
    );
}

#[test]
fn super_setter_uses_its_own_parameter_representation() {
    let semantic = snapshot_class_project(
        "super-setter-parameter",
        "class Base {
             constructor(public value: number) {}
             get x(): unknown { return this.value; }
             set x(n: number) { this.value = n; }
         }
         class Middle extends Base {
             override get x(): number { return this.value; }
             override set x(n: number) { super.x = n + 1; }
         }
         export function make(n: number): number {
             const x = new Middle(n); x.x = n + 2; return x.value;
         }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.uncompiled.is_empty(),
        "{:?}",
        lowered.program.uncompiled
    );
    let setter = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "Middle#set x")
        .unwrap();
    let args = setter
        .values
        .iter()
        .find_map(|op| match &op.kind {
            super::OpKind::Call {
                callee: super::Callee::Direct(name),
                args,
                ..
            } if name == "Base#set x" => Some(args),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        setter.values[args[1].0 as usize].ty,
        super::HirType::Float { bits: 64 }
    );
}

#[test]
fn implicit_generic_fields_use_the_declaring_class_specialization() {
    let semantic = snapshot_class_project(
        "generic-implicit-super-fields",
        "class Base<T> {
             constructor(public value: T) {}
             read(): T { return this.value; }
             get x(): T { return this.value; }
             set x(v: T) { this.value = v; }
         }
         class Middle<T> extends Base<T> { method = super.read(); getter = super.x; setter = (super.x = this.value); }
         class Leaf extends Middle<number> { constructor(v: number) { super(v); } }
         export function make(n: number): number {
             const leaf = new Leaf(n);
             return leaf.method + leaf.getter + leaf.setter;
         }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.uncompiled.is_empty(),
        "{:?}",
        lowered.program.uncompiled
    );
    let leaf = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "Leaf#constructor")
        .unwrap();
    for (member, ty) in [
        ("#read", super::HirType::Float { bits: 64 }),
        ("#get x", super::HirType::Float { bits: 64 }),
        ("#set x", super::HirType::Void),
    ] {
        assert!(
            leaf.values.iter().any(|op| {
                matches!(&op.kind, super::OpKind::Call { callee: super::Callee::Direct(name), .. }
                if name.starts_with("Base<") && name.ends_with(member))
                    && op.ty == ty
            }),
            "{member}"
        );
    }
}

#[test]
fn generic_constructor_can_carry_a_constructor_free_chain() {
    let semantic = snapshot_class_project(
        "generic-constructor-free-super",
        "let input = 0;
         function read(n: number): number { if (n < 0) throw n; return n; }
         class Base { value = read(input); }
         class Middle extends Base {}
         class Leaf<T> extends Middle { constructor(public t: T) { super(); } }
         export function make(n: number): number {
             input = n;
             try { const x = new Leaf<number>(n); return x.value + x.t; } catch { return 100; }
         }",
    );
    let lowered = super::lower(&semantic);
    assert!(
        lowered.program.uncompiled.is_empty(),
        "{:?}",
        lowered.program.uncompiled
    );
    let leaf = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name.starts_with("Leaf<") && func.name.ends_with("#constructor@raises"))
        .expect("the concrete generic constructor must have a raising copy");
    assert!(calls_directly(leaf, "read@raises"));
}

#[test]
fn refusing_a_specialized_field_initializer_restores_the_caller_substitution() {
    let semantic = snapshot_class_project(
        "refused-specialized-field",
        "class Base<T> { field = eval('1') as T; following = 'after' as unknown as T; }
         export function make(): number { return new Base<number>().field; }",
    );
    let snapshot = super::LoweringSnapshot::new(&semantic);
    let mut probe = FuncBuilder::probe(&snapshot);
    let instance = crate::hir::generics::instantiations(&snapshot)
        .into_values()
        .flatten()
        .next()
        .unwrap();
    let class = probe.class_declaration_at(instance.ty).unwrap();
    let declared = super::instance_type_of(&snapshot, class).unwrap();
    let param_ty = snapshot.type_arguments[&declared][0];
    let initializers: Vec<_> = probe
        .children(class)
        .into_iter()
        .filter_map(|member| super::class_members::instance_initializer(&probe, member))
        .collect();
    let [initializer, following] = initializers.as_slice() else {
        panic!("expected both field initializers");
    };
    std::rc::Rc::make_mut(&mut probe.class_instances).insert(instance.ty, instance.substitution);
    let caller_type = super::HirType::Managed(super::ManagedType::String);
    probe.substitution.insert(param_ty, caller_type.clone());

    let result = probe.with_class_substitution(instance.ty, |builder| {
        assert_eq!(
            builder.represent(param_ty),
            Some(super::HirType::Float { bits: 64 })
        );
        builder.lower_expression(*initializer)
    });
    assert!(result.is_err(), "eval must be refused");
    assert_eq!(probe.type_of(*following), Some(caller_type.clone()));
    let value = probe.lower_expression(*following).unwrap();
    assert_eq!(probe.values[value.0 as usize].ty, caller_type);
}

#[test]
fn deep_thenables_test_the_nearest_override_first() {
    use nts_semantic_schema::TypeId;
    let snapshot = SemanticSnapshot::default();
    let indexed = super::LoweringSnapshot::new(&snapshot);
    let mut hierarchy = super::Hierarchy::default();
    for child in 1..=80 {
        hierarchy.base.insert(TypeId(child), TypeId(child - 1));
    }
    let mut probe = FuncBuilder::probe(&indexed);
    probe.hierarchy = &hierarchy;
    for depth in [8, 80] {
        let thenables = std::rc::Rc::make_mut(&mut probe.thenables);
        thenables.classes.clear();
        for class in [depth - 1, depth] {
            thenables
                .classes
                .insert(TypeId(class), super::Thenable::Job(0));
        }
        assert_eq!(
            probe.thenable_candidates(&super::HirType::Erased),
            [TypeId(depth), TypeId(depth - 1)]
        );
    }
}

#[test]
fn deep_objc_dispatch_keeps_every_override_in_inheritance_order() {
    for depth in [8, 80] {
        let mut snapshot = SemanticSnapshot::default();
        let mut classes = Vec::new();
        let mut symbols = Vec::new();
        for class in 0..=depth {
            let at = node(
                &mut snapshot,
                NodeKind::Syntax(syntax::CLASS_DECLARATION),
                None,
            );
            let symbol = query_symbol(
                &mut snapshot,
                &format!("C{class}"),
                nts_semantic_schema::SymbolFlags::CLASS,
                at,
            );
            if let Some(base) = symbols.last().copied() {
                let heritage = node(
                    &mut snapshot,
                    NodeKind::Syntax(syntax::HERITAGE_CLAUSE),
                    Some(at),
                );
                let applied = node(
                    &mut snapshot,
                    NodeKind::Syntax(syntax::EXPRESSION_WITH_TYPE_ARGUMENTS),
                    Some(heritage),
                );
                let name = node(
                    &mut snapshot,
                    NodeKind::Syntax(syntax::IDENTIFIER),
                    Some(applied),
                );
                snapshot.nodes[name.0 as usize].symbol = Some(base);
            }
            classes.push(at);
            symbols.push(symbol);
        }
        let root_method = declaration(
            &mut snapshot,
            classes[0],
            syntax::METHOD_DECLARATION,
            Some("m"),
            true,
        );
        for class in [depth - 1, depth] {
            declaration(
                &mut snapshot,
                classes[class],
                syntax::METHOD_DECLARATION,
                Some("m"),
                true,
            );
        }
        let indexed = super::LoweringSnapshot::new(&snapshot);
        let hierarchy = super::Hierarchy {
            objc_classes: classes.clone(),
            ..super::Hierarchy::default()
        };
        let mut probe = FuncBuilder::probe(&indexed);
        probe.hierarchy = &hierarchy;
        let dispatch = probe.objc_dispatch(classes[0], root_method, "m").unwrap();
        assert_eq!(dispatch.exact.len(), depth + 1);
        assert_eq!(
            dispatch
                .overriders
                .iter()
                .map(|arm| arm.tested)
                .collect::<Vec<_>>(),
            [classes[depth], classes[depth - 1]]
        );
    }
}
