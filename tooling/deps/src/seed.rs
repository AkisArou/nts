//! Recovered sources can seed resolution; only the current program admits them.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use nts_frontend_tsrs::ProjectSpec;

use crate::{Error, emit, manifest::Manifest, resolution};

type Observation = (Utf8PathBuf, String, Utf8PathBuf);

pub(super) struct Seed {
    pub known: BTreeSet<Observation>,
    pub config: Option<ProjectSpec>,
}

impl Seed {
    pub(super) fn new(
        project: &Utf8Path,
        tsconfig: &Utf8Path,
        generated_path: &Utf8Path,
        workspace: &Utf8Path,
    ) -> Result<Self, Error> {
        let lock = current_lock(workspace);
        let vendor = workspace.join(".nts/vendor");
        let mut known = BTreeSet::new();
        let mut paths = BTreeMap::new();
        for (name, package) in lock.packages {
            let source = Utf8PathBuf::from(package.source);
            for (specifier, target) in package.resolved {
                known.insert((source.clone(), specifier, Utf8PathBuf::from(target)));
            }
            let root = vendor.join(emit::package_dir(&format!("{name}@{}", package.version)));
            for (specifier, target) in package.mapped {
                let file = root.join(target);
                if file.is_file() {
                    paths.insert(specifier, vec![file.to_string()]);
                }
            }
        }
        // The seed changes lookup targets, never roots. Extending the user's
        // real config keeps its current include/files/references authoritative.
        let config = (!paths.is_empty())
            .then(|| {
                emit::generated_config(
                    generated_path.to_owned(),
                    &crate::relative(project, tsconfig),
                    &crate::relative_dir(project, workspace),
                    &paths,
                    &crate::inherited_paths(tsconfig),
                )
            })
            .transpose()?;
        Ok(Self { known, config })
    }
}

/// A newly reached vendor entry retains its installed recovery provenance.
/// This never inserts a module: an actual root-reachable resolution is required.
pub(super) fn restore(resolution: &mut resolution::Resolution, workspace: &Utf8Path) {
    let lock = current_lock(workspace);
    let vendor = workspace.join(".nts/vendor");
    for module in &mut resolution.modules {
        for (name, package) in &lock.packages {
            let root = vendor.join(emit::package_dir(&format!("{name}@{}", package.version)));
            let Some(target) = package.mapped.get(&module.specifier) else {
                continue;
            };
            if module.file != root.join(target) {
                continue;
            }
            let Some(original) = package.resolved.get(&module.specifier) else {
                continue;
            };
            module.file = Utf8PathBuf::from(original);
            module.package = Some(resolution::PackageRef {
                name: name.clone(),
                version: package.version.clone(),
                dir: Utf8PathBuf::from(&package.source),
            });
            break;
        }
    }
}

fn current_lock(workspace: &Utf8Path) -> emit::Lock {
    let mut lock = emit::read_lock(workspace);
    lock.packages.retain(|_, package| {
        Manifest::read(&Utf8Path::new(&package.source).join("package.json"))
            .is_ok_and(|manifest| manifest.version == package.version)
    });
    lock
}
