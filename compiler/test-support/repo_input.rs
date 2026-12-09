//! Repository inputs for tests. Keep literal claims beside their callers.

use std::path::{Component, Path, PathBuf};

fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(super::REPO_INPUT_MANIFEST_DEPTH)
        .expect("repository input workspace lies above the Cargo manifest")
}

fn owned_path(root: &Path, claim: &str, relative: &Path) -> PathBuf {
    assert!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|component| matches!(component, Component::Normal(_))),
        "invalid descendant {} of repository input claim {claim:?}",
        relative.display()
    );
    root.join(relative)
}

/// A file whose repository bytes are declared by the calling test source.
#[allow(dead_code)] // A harness can use only the input forms it needs.
pub(crate) fn file(path: &'static str) -> PathBuf {
    owned_path(workspace(), path, Path::new(path))
}

/// A directory whose tsconfig.json is a declared compiled-program input.
#[allow(dead_code)] // A harness can use only the input forms it needs.
pub(crate) fn project(path: &'static str) -> PathBuf {
    owned_path(workspace(), path, Path::new(path))
}

/// A declared population, including dynamically selected descendants.
pub(crate) struct RepoDirectory {
    claim: &'static str,
    path: PathBuf,
}

#[allow(dead_code)] // A harness can use only the input forms it needs.
pub(crate) fn directory(path: &'static str) -> RepoDirectory {
    RepoDirectory {
        claim: path,
        path: owned_path(workspace(), path, Path::new(path)),
    }
}

impl RepoDirectory {
    #[allow(dead_code)] // Enumeration can consume the path without joining.
    pub(crate) fn as_path(&self) -> &Path {
        &self.path
    }

    #[allow(dead_code)] // A harness can enumerate without reading a child.
    pub(crate) fn join(&self, descendant: impl AsRef<Path>) -> PathBuf {
        owned_path(&self.path, self.claim, descendant.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_claim_contains_its_descendants() {
        let claim = directory("tests/inputs");
        assert_eq!(
            claim.join("nested/input.ts"),
            claim.as_path().join("nested/input.ts")
        );
        for escape in [
            Path::new("..").to_path_buf(),
            Path::new("nested/../../elsewhere").to_path_buf(),
            workspace().join("elsewhere"),
        ] {
            let error = std::panic::catch_unwind(|| claim.join(&escape))
                .expect_err("escaping the claimed directory should fail");
            let diagnostic = error
                .downcast_ref::<String>()
                .expect("formatted diagnostic");
            assert!(diagnostic.contains(claim.claim), "{diagnostic}");
        }
    }
}
