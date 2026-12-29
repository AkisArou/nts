//! The source contract every generated benchmark driver executes.
//!
//! Plan before lowering: a refused `work` remains the subject, and a string
//! renderer appearing before it can never become a numeric native ABI.

use anyhow::{Context, Result, bail, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir;
use nts_frontend_ts::Frontend;
use nts_semantic_schema::{
    LiteralValue, NodeData, NodeId, NodeKind, SemanticSnapshot, SignatureId, SymbolId, TypeId,
    TypeKind, VariableKind, children, syntax, walk,
};

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Workload {
    pub roots: Vec<String>,
    numeric: Option<Numeric>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Numeric {
    pub callee: String,
    seed: f64,
    /// How the call answers: with its number, or with a promise of one.
    #[serde(default)]
    pub answer: Answer,
}

/// How a workload's call delivers its number.
///
/// An event-loop workload cannot answer synchronously: its timers, promise
/// jobs and I/O completions run only after the call returns to the loop. So
/// it answers with `Promise<number>`, and every driver waits for that promise
/// before the call counts as done -- node and Bun by `await`, a native driver
/// by joining it on the libuv host -- so one call is one fixed amount of
/// event-loop work in every column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Answer {
    /// `(number) => number`.
    #[default]
    Returned,
    /// `(number) => Promise<number>`.
    Promised,
}

impl Numeric {
    /// A floating literal in C++, Java and JavaScript, including negative zero.
    #[must_use]
    pub fn input(&self) -> String {
        format!("{:e}", self.seed)
    }
}

impl Workload {
    /// A launch case's workload: the whole program, evaluated from its
    /// module's top level, with no exported call.
    #[must_use]
    pub fn whole_program() -> Self {
        Self {
            roots: vec![hir::lower::MODULE_INIT.to_owned()],
            numeric: None,
        }
    }

    pub fn numeric(&self) -> Result<&Numeric> {
        self.numeric
            .as_ref()
            .context("benchmark requires an explicit driver")
    }

    pub fn from_source(snapshot: &SemanticSnapshot, entry: &Utf8Path) -> Result<Self> {
        let case = entry
            .parent()
            .context("benchmark source has no case directory")?;
        let custom = ["driver.cpp", "driver.java", "driver.mjs"]
            .iter()
            .all(|driver| case.join(driver).exists());
        let module = snapshot
            .modules
            .iter()
            .find(|module| snapshot.sources[module.file.0 as usize].display_path == entry)
            .with_context(|| format!("benchmark source module is missing: {entry}"))?;
        let functions: Vec<_> = module
            .exports
            .iter()
            .filter_map(|(name, symbol)| {
                signature(snapshot, *symbol).map(|signature| (name, signature))
            })
            .collect();
        ensure!(
            !functions.is_empty(),
            "{entry} exports no benchmark function"
        );
        let (mut roots, numeric) = if custom {
            (
                functions.iter().map(|(name, _)| (*name).clone()).collect(),
                None,
            )
        } else {
            let named = functions.iter().find(|(name, _)| name.as_str() == "work");
            let (name, signature) = if let Some(function) = named {
                ensure!(
                    compatible(snapshot, function.1).is_some(),
                    "{entry}: exported work must have the contract (number) => number or (number) => Promise<number>"
                );
                function
            } else {
                ensure!(
                    !module.exports.iter().any(|(name, _)| name == "work"),
                    "{entry}: exported work is not a numeric benchmark function"
                );
                let mut candidates = functions
                    .iter()
                    .filter(|(_, signature)| compatible(snapshot, *signature).is_some());
                let function = candidates.next().with_context(|| format!(
                    "{entry}: no exported function has the contract (number) => number or (number) => Promise<number>; provide explicit drivers"))?;
                ensure!(
                    candidates.next().is_none(),
                    "{entry}: ambiguous numeric benchmark exports; export work or provide explicit drivers"
                );
                function
            };
            let answer =
                compatible(snapshot, *signature).context("selected benchmark signature changed")?;
            let symbol = module
                .exports
                .iter()
                .find(|(export, _)| export == *name)
                .map(|(_, symbol)| *symbol)
                .context("selected benchmark binding disappeared")?;
            direct_binding(snapshot, symbol, entry, name)?;
            let seed_symbol = module
                .exports
                .iter()
                .find(|(name, _)| name == "seed")
                .map(|(_, symbol)| *symbol)
                .with_context(|| format!("{entry}: missing exported const seed benchmark input"))?;
            let seed = seed(snapshot, seed_symbol)
                .with_context(|| format!("{entry}: invalid benchmark input seed"))?;
            (
                vec![(*name).clone()],
                Some(Numeric {
                    callee: (*name).clone(),
                    seed,
                    answer,
                }),
            )
        };
        roots.push(hir::lower::MODULE_INIT.to_owned());
        Ok(Self { roots, numeric })
    }
}

/// A scalar C entry has no closure environment, overload implementation ABI,
/// or renamed import to guess. Other shapes retain the explicit-driver path.
fn direct_binding(
    snapshot: &SemanticSnapshot,
    id: SymbolId,
    entry: &Utf8Path,
    name: &str,
) -> Result<()> {
    let symbol = &snapshot.symbols[walk::denoted(snapshot, id).0 as usize];
    let declarations: Vec<_> = symbol
        .declarations
        .iter()
        .copied()
        .filter(|id| walk::kind_of(snapshot, *id) == Some(syntax::FUNCTION_DECLARATION))
        .collect();
    ensure!(
        declarations.len() == 1,
        "{entry}: numeric benchmark requires one direct function declaration; provide explicit drivers"
    );
    let declaration = declarations[0];
    let file = snapshot.nodes[declaration.0 as usize].origin.location.file;
    ensure!(
        snapshot.sources[file.0 as usize].display_path == entry
            && walk::parent(snapshot, declaration).and_then(|id| walk::kind_of(snapshot, id))
                == Some(syntax::SOURCE_FILE)
            && child(snapshot, declaration, "name").and_then(|id| walk::text_of(snapshot, id))
                == Some(name)
            && child(snapshot, declaration, "body").is_some(),
        "{entry}: benchmark binding must name its local implementation; provide explicit drivers"
    );
    Ok(())
}

fn signature(snapshot: &SemanticSnapshot, id: SymbolId) -> Option<SignatureId> {
    let symbol = &snapshot.symbols[walk::denoted(snapshot, id).0 as usize];
    symbol
        .declarations
        .iter()
        .filter_map(|node| snapshot.node_types.get(node).copied())
        .chain(symbol.ty)
        .find_map(|ty| match snapshot.types[ty.0 as usize].kind {
            TypeKind::Function(signature)
                if !snapshot.signatures[signature.0 as usize].is_construct =>
            {
                Some(signature)
            }
            _ => None,
        })
}

/// How a signature answers, when it is a benchmark's: one required number in,
/// and a number or a promise of one out.
fn compatible(snapshot: &SemanticSnapshot, signature: SignatureId) -> Option<Answer> {
    let signature = &snapshot.signatures[signature.0 as usize];
    let takes = signature.type_parameters.is_empty()
        && signature.this_type.is_none()
        && signature.parameters.len() == 1
        && !signature.parameters[0].optional
        && !signature.parameters[0].rest
        && numeric(snapshot, signature.parameters[0].ty);
    if !takes {
        None
    } else if numeric(snapshot, signature.return_type) {
        Some(Answer::Returned)
    } else if promised_number(snapshot, signature.return_type) {
        Some(Answer::Promised)
    } else {
        None
    }
}

/// The library's `Promise<number>`, by the checker's identity and type
/// argument: a class of the program's named `Promise` is not one, and the
/// payload is read from the type, so an inferred `async` return counts.
fn promised_number(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    snapshot.provided_name(ty) == Some("Promise")
        && snapshot.type_arguments.get(&ty).is_some_and(
            |arguments| matches!(arguments.as_slice(), [payload] if numeric(snapshot, *payload)),
        )
}

fn numeric(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    matches!(
        snapshot.types[ty.0 as usize].kind,
        TypeKind::Number | TypeKind::Literal(LiteralValue::Number(_))
    )
}

fn seed(snapshot: &SemanticSnapshot, id: SymbolId) -> Result<f64> {
    let symbol = &snapshot.symbols[walk::denoted(snapshot, id).0 as usize];
    ensure!(
        symbol
            .declarations
            .iter()
            .filter_map(|id| snapshot.node_types.get(id).copied())
            .chain(symbol.ty)
            .any(|ty| numeric(snapshot, ty)),
        "seed must have numeric type"
    );
    let declaration = symbol
        .declarations
        .iter()
        .copied()
        .find(|id| walk::kind_of(snapshot, *id) == Some(syntax::VARIABLE_DECLARATION))
        .context("seed must be a const variable declaration")?;
    let parent = walk::parent(snapshot, declaration).context("seed has no declaration list")?;
    ensure!(
        walk::kind_of(snapshot, parent) == Some(syntax::VARIABLE_DECLARATION_LIST)
            && VariableKind::from_flags(snapshot.nodes[parent.0 as usize].flags)
                == VariableKind::Const,
        "seed must be const"
    );
    let mut at = child(snapshot, declaration, "initializer").context("seed has no initializer")?;
    let mut negative = false;
    for _ in 0..64 {
        match walk::kind_of(snapshot, at) {
            Some(syntax::NUMERIC_LITERAL) => {
                // Read the initializer's value, never the binding's asserted
                // literal type: `13 as 12` still supplies thirteen at runtime.
                let ty = snapshot
                    .node_types
                    .get(&at)
                    .context("seed literal has no type")?;
                let TypeKind::Literal(LiteralValue::Number(value)) =
                    snapshot.types[ty.0 as usize].kind
                else {
                    bail!("seed initializer is not a numeric literal");
                };
                let value = if negative { -value } else { value };
                ensure!(value.is_finite(), "seed must be finite");
                return Ok(value);
            }
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                | syntax::AS_EXPRESSION
                | syntax::TYPE_ASSERTION_EXPRESSION
                | syntax::NON_NULL_EXPRESSION,
            ) => {
                at = child(snapshot, at, "expression").context("seed expression is missing")?;
            }
            Some(syntax::PREFIX_UNARY_EXPRESSION) => {
                let small = match snapshot.nodes[at.0 as usize].data {
                    NodeData::Children { small, .. } | NodeData::Flags { small } => {
                        small & syntax::prefix_operator::MASK
                    }
                    NodeData::ListLength(_) => bail!("seed unary operator is missing"),
                };
                match small {
                    syntax::prefix_operator::MINUS => negative = !negative,
                    syntax::prefix_operator::PLUS => {}
                    _ => bail!("seed must be a static numeric literal"),
                }
                at = child(snapshot, at, "operand").context("seed unary operand is missing")?;
            }
            _ => bail!("seed must be a static numeric literal"),
        }
    }
    bail!("benchmark seed expression exceeds validation budget")
}

/// Decode named semantic child roles, including annotations and `JSDoc`, from
/// the schema's own property table. Source formatting never participates.
fn child(snapshot: &SemanticSnapshot, id: NodeId, role: &str) -> Option<NodeId> {
    let node = &snapshot.nodes[id.0 as usize];
    let NodeKind::Syntax(kind) = node.kind else {
        return None;
    };
    let at = children::properties(kind)
        .iter()
        .position(|name| *name == role)?;
    let NodeData::Children { present, .. } = node.data else {
        return None;
    };
    if present & (1 << at) == 0 {
        return None;
    }
    let offset = (present & ((1 << at) - 1)).count_ones() as usize;
    node.children
        .iter()
        .filter(
            |id| !matches!(walk::kind_of(snapshot, **id), Some(kind) if children::is_jsdoc(kind)),
        )
        .nth(offset)
        .copied()
}

/// The file that makes a case a launch row: its `case.ts` is a whole program,
/// launched by the launch timer (tooling/bench/README.md, "Launch rows" and
/// "Peak-RSS rows").
const LAUNCH_MARKER: &str = "launch.json";

/// Whether `case` is a launch row. Only its presence routes the case here:
/// what the marker says, and whether it is well formed, is checked by its one
/// reader, tooling/bench/launch-marker.ts, before anything is measured.
#[must_use]
pub fn is_launch_case(case: &Utf8Path) -> bool {
    case.join(LAUNCH_MARKER).exists()
}

/// Capture the typechecked source that the workload selector and benchmark emitters use.
pub fn capture_snapshot(tsconfig: &Utf8Path) -> Result<nts_semantic_schema::SemanticSnapshot> {
    let cwd = Utf8PathBuf::from_path_buf(std::env::current_dir()?)
        .map_err(|_| anyhow::anyhow!("the benchmark directory is not UTF-8"))?;
    let mut source = Frontend::new(cwd).with_checkers(std::num::NonZeroU16::MIN);
    let snapshot = source
        .snapshot_for_compilation(tsconfig)
        .with_context(|| format!("capturing {tsconfig}"))?;
    let target = nts_build::source_builtins::SourceTarget::host("c");
    let snapshot = nts_build::source_builtins::bind(
        &mut source,
        tsconfig,
        snapshot,
        target,
        nts_build::source_builtins::SourceRoots::default(),
    )?;
    if snapshot.has_errors() {
        // Every error where it is: a corpus captured as one program would
        // otherwise name its configuration and never the case that failed.
        const SHOWN: usize = 20;
        let errors: Vec<_> = snapshot
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == nts_diagnostics::Severity::Error)
            .collect();
        let mut lines: Vec<_> = errors
            .iter()
            .take(SHOWN)
            .map(|diagnostic| nts_diagnostics::diagnostic_line(&snapshot.sources, diagnostic))
            .collect();
        if errors.len() > SHOWN {
            lines.push(format!("and {} more", errors.len() - SHOWN));
        }
        bail!("{tsconfig} does not typecheck:\n  {}", lines.join("\n  "));
    }
    Ok(snapshot)
}
