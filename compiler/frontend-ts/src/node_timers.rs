//! Add the timer source provider only for a checked Node timer call.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use nts_semantic_schema::{
    DeclarationIdentity, ModuleId, NodeId, NodeKind, SemanticSnapshot, SnapshotError, TypeKind,
    schema::NodeTimerProvider, syntax,
};

use crate::planning::{BundledSource, CapturePlanner, Planned, SourceWorld};

const ENTRY: &str = "native.mts";

/// The provider each bundled timer source names.
const PROVIDER: &str = "node-timers";

macro_rules! source {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../runtime/node/timers/",
            $path
        ))
    };
}

const SOURCES: &[(&str, &str)] = &[
    (ENTRY, source!("bundled/native.ts")),
    ("host.mts", source!("bundled/host.ts")),
    ("activity.mts", source!("bundled/activity.ts")),
    ("timeout.mts", source!("src/timeout.ts")),
    ("linkedlist.mts", source!("src/linkedlist.ts")),
    ("priority-queue.mts", source!("src/priority-queue.ts")),
];

pub(crate) struct TimerPlanner<'a> {
    extra: &'a BTreeMap<Utf8PathBuf, BundledSource>,
    root: Option<Utf8PathBuf>,
}

type Calls = Vec<(DeclarationIdentity, DeclarationIdentity)>;

impl<'a> TimerPlanner<'a> {
    pub(crate) fn new(extra: &'a BTreeMap<Utf8PathBuf, BundledSource>) -> Self {
        Self { extra, root: None }
    }

    pub(crate) fn bind(
        &self,
        snapshot: &mut SemanticSnapshot,
        calls: &Calls,
    ) -> Result<(), SnapshotError> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        let entry = root.join(ENTRY);
        let error = |item: &str| {
            SnapshotError::Project(format!("Node timer provider {entry} lacks {item}"))
        };
        let (index, module) = snapshot
            .modules
            .iter()
            .enumerate()
            .find(|(_, module)| snapshot.sources[module.file.0 as usize].display_path == entry)
            .ok_or_else(|| error("a module"))?;
        let function = |name| {
            let (_, symbol) = module.exports.iter().find(|(key, _)| key == name)?;
            let mut symbol = &snapshot.symbols[symbol.0 as usize];
            while let Some(target) = symbol.aliased {
                symbol = &snapshot.symbols[target.0 as usize];
            }
            symbol.declarations.first().copied()
        };
        let schedule = function("scheduleNodeTimer").ok_or_else(|| error("scheduleNodeTimer"))?;
        let cancel = function("cancelNodeTimer").ok_or_else(|| error("cancelNodeTimer"))?;
        let signature = snapshot
            .declared_signatures
            .get(&schedule)
            .copied()
            .or_else(|| {
                let ty = snapshot.node_types.get(&schedule)?;
                let TypeKind::Function(signature) = snapshot.types[ty.0 as usize].kind else {
                    return None;
                };
                Some(signature)
            })
            .ok_or_else(|| error("a scheduleNodeTimer signature"))?;
        let timeout = snapshot.signatures[signature.0 as usize].return_type;
        snapshot.node_timers = Some(NodeTimerProvider {
            timeout,
            schedule,
            cancel,
        });
        let module = ModuleId(u32::try_from(index).map_err(|_| error("a module identity"))?);
        let user_modules: rustc_hash::FxHashSet<_> =
            calls.iter().map(|(site, _)| &site.source.path).collect();
        for importing in &mut snapshot.modules {
            let path = &snapshot.sources[importing.file.0 as usize].display_path;
            if user_modules.contains(path) {
                importing.imports.insert(0, module);
            }
        }
        snapshot.validate()
    }
}

fn calls(world: &SourceWorld<'_>) -> Result<Calls, SnapshotError> {
    let mut calls = Vec::new();
    if world.has_node_timers {
        for (id, node) in (0..=u32::MAX).zip(world.nodes()) {
            if node.kind == NodeKind::Syntax(syntax::CALL_EXPRESSION)
                && let Some(call) = world.types().node_timer_call(NodeId(id))?
            {
                calls.push(call);
            }
        }
        calls.sort_unstable();
    }
    Ok(calls)
}

impl CapturePlanner for TimerPlanner<'_> {
    type Plan = Calls;
    type Error = SnapshotError;

    fn plan(&mut self, world: &SourceWorld<'_>) -> Result<Planned<Self::Plan>, Self::Error> {
        let plan = calls(world)?;
        let Some((site, _)) = plan.first() else {
            return Ok(Planned {
                plan,
                source_roots: self.extra.keys().cloned().collect(),
            });
        };
        // A caller is already inside any rootDir set by the project.
        let parent = site.source.path.parent().ok_or_else(|| {
            SnapshotError::Project(format!("no parent directory for {}", site.source.path))
        })?;
        let root = parent.join(".nts/bundled-timers/node/timers/src");
        let source_roots = SOURCES
            .iter()
            .map(|(path, _)| root.join(path))
            .chain(self.extra.keys().cloned())
            .collect();
        self.root = Some(root);
        Ok(Planned { plan, source_roots })
    }

    fn bundled_text(&self, root: &Utf8Path) -> Option<BundledSource> {
        if let Some(source) = self.extra.get(root) {
            return Some(source.clone());
        }
        let path = root.strip_prefix(self.root.as_ref()?).ok()?;
        let (_, text) = SOURCES.iter().find(|(name, _)| path == *name)?;
        // The shared sources run directly on Node with .ts imports. The
        // bundled ESM roots use normal .mjs specifiers so compiler options
        // such as allowImportingTsExtensions do not leak across the seam.
        // The provider brings the shared scheduler and the standalone host
        // into one virtual directory.
        Some(BundledSource {
            provider: PROVIDER,
            text: text.replace("\"../src/", "\"./").replace(".ts\"", ".mjs\""),
        })
    }

    fn verify(&mut self, world: &SourceWorld<'_>, plan: &Self::Plan) -> Result<(), Self::Error> {
        if calls(world)? == *plan {
            Ok(())
        } else {
            Err(SnapshotError::Project(
                "Node timer overloads changed when adding the timer source".into(),
            ))
        }
    }
}
