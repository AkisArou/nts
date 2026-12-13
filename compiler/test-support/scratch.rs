//! Owned test artifacts, shared by integration tests without a product dependency.

use camino::{Utf8Path, Utf8PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Keep this owner alive until the last compiler or tool has read its files.
/// Unwinding removes them too; `NTS_KEEP_TEST_SCRATCH=1` keeps and names them.
#[derive(Debug)]
struct ScratchRoot {
    path: Utf8PathBuf,
    keep: bool,
}

#[derive(Debug)]
struct OwnedValue<T> {
    value: T,
    root: Arc<ScratchRoot>,
}

#[derive(Debug)]
#[must_use = "hold the scratch directory until its artifacts have been read"]
pub(crate) struct ScratchValue<T> {
    state: Arc<OwnedValue<T>>,
}

pub(crate) type ScratchDir<P = Utf8PathBuf> = ScratchValue<P>;

impl ScratchDir {
    /// Plain cargo tests fall back to the compile-time target directory.
    #[allow(dead_code)] // Included by tests that use custom parents too.
    pub(crate) fn in_target(name: &str) -> Self {
        Self::new(&target_parent(), name)
    }

    pub(crate) fn new(parent: &Utf8Path, name: &str) -> Self {
        assert_target_parent(parent);
        Self::create(parent, name, std::convert::identity, true)
    }

    /// A fresh owned path, initially absent, for a file or a directory that
    /// the fixture itself creates. The private namespace already exists.
    #[allow(dead_code)]
    pub(crate) fn path_in_target(name: &str) -> Self {
        Self::create(&target_parent(), name, std::convert::identity, false)
    }
}

#[allow(dead_code)]
pub(crate) fn target_parent() -> Utf8PathBuf {
    std::env::var("NTS_TEST_SCRATCH_ROOT").map_or_else(
        |_| {
            if let Some(parent) = option_env!("CARGO_TARGET_TMPDIR") {
                Utf8Path::new(parent)
                    .parent()
                    .expect("Cargo target temporary has a parent")
                    .join("test-scratch")
            } else {
                // Cargo sets CARGO_TARGET_TMPDIR only for integration targets.
                // Library tests still own scratch inside their pool tree.
                let manifest = Utf8Path::new(env!("CARGO_MANIFEST_DIR"));
                let workspace = manifest
                    .ancestors()
                    .find(|at| {
                        std::fs::read_to_string(at.join("Cargo.toml"))
                            .is_ok_and(|text| text.lines().any(|line| line.trim() == "[workspace]"))
                    })
                    .unwrap_or(manifest);
                workspace.join("target/test-scratch")
            }
        },
        Utf8PathBuf::from,
    )
}

/// Explicit custom fixture parents may be outside a target, or beneath its
/// owner root. A spelled-out top-level target path is never silently moved.
fn assert_target_parent(parent: &Utf8Path) {
    if std::env::var("NTS_TEST_SCRATCH_ROOT")
        .is_ok_and(|root| parent.starts_with(Utf8Path::new(&root)))
    {
        return;
    }
    let components: Vec<_> = parent.components().collect();
    for (at, component) in components.iter().enumerate() {
        if component.as_str() == "target" {
            assert!(
                components
                    .get(at + 1)
                    .is_some_and(|part| part.as_str() == "test-scratch"),
                "test scratch parent {parent} bypasses target/test-scratch; use ScratchDir::in_target"
            );
        }
    }
}

/// The same owner for tests that use standard-library paths.
#[allow(dead_code)]
pub(crate) type StdScratchDir = ScratchDir<std::path::PathBuf>;

impl StdScratchDir {
    #[allow(dead_code)]
    pub(crate) fn in_std_target(name: &str) -> Self {
        Self::create(&target_parent(), name, Utf8PathBuf::into_std_path_buf, true)
    }

    #[allow(dead_code)]
    pub(crate) fn path_in_std_target(name: &str) -> Self {
        Self::create(
            &target_parent(),
            name,
            Utf8PathBuf::into_std_path_buf,
            false,
        )
    }
}

impl<P: AsRef<std::path::Path>> ScratchDir<P> {
    fn create(
        parent: &Utf8Path,
        name: &str,
        convert: fn(Utf8PathBuf) -> P,
        directory: bool,
    ) -> Self {
        assert!(
            !name.is_empty()
                && std::path::Path::new(name)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "test scratch name must be a relative path: {name}"
        );
        let label: String = name
            .chars()
            .take(80)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|error| panic!("create test scratch parent {parent}: {error}"));
        let root = loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("{}-{label}-{serial}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("create test scratch {path}: {error}"),
            }
        };
        let keep = std::env::var_os("NTS_KEEP_TEST_SCRATCH").is_some_and(|value| value == "1");
        if keep {
            eprintln!("NTS_KEEP_TEST_SCRATCH=1: {root}");
        }
        let path = convert(root.join(name));
        let owner = Self {
            state: Arc::new(OwnedValue {
                value: path,
                root: Arc::new(ScratchRoot { path: root, keep }),
            }),
        };
        if directory {
            std::fs::create_dir_all(owner.state.value.as_ref()).unwrap_or_else(|error| {
                panic!(
                    "create test scratch path {}: {error}",
                    owner.state.value.as_ref().display()
                )
            });
        }
        owner
    }
}

impl<T> ScratchValue<T> {
    /// A unit or another resource may borrow this fixture's unique namespace.
    #[allow(dead_code)]
    pub(crate) fn namespace(&self) -> &str {
        self.state
            .root
            .path
            .file_name()
            .expect("a private scratch root")
    }

    #[allow(dead_code)]
    pub(crate) fn share(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }

    /// The result and its files share one lifetime, even when the result is a
    /// config path, a snapshot or a prepared program rather than a directory.
    #[allow(dead_code)]
    pub(crate) fn hold<U>(&self, value: U) -> ScratchValue<U> {
        ScratchValue {
            state: Arc::new(OwnedValue {
                value,
                root: Arc::clone(&self.state.root),
            }),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn map<U>(&self, map: impl FnOnce(&T) -> U) -> ScratchValue<U> {
        self.hold(map(&self.state.value))
    }
}

impl<T: std::fmt::Display> std::fmt::Display for ScratchValue<T> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.state.value.fmt(out)
    }
}

impl<T> std::ops::Deref for ScratchValue<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.state.value
    }
}

impl<T, U: ?Sized> AsRef<U> for ScratchValue<T>
where
    T: AsRef<U>,
{
    fn as_ref(&self) -> &U {
        self.state.value.as_ref()
    }
}

/// Create a new executable file that a test then runs.
///
/// A harness runs its cases as threads of one process, and any of them may
/// spawn a child at any moment. A child holds a copy of every descriptor this
/// process has open until it reaches `exec` (close-on-exec acts only then), and
/// the kernel refuses to run a file while any descriptor holds it open for
/// writing (`ETXTBSY`). It counts per inode, so writing elsewhere and renaming
/// does not help. The file is therefore written by a short-lived `/bin/sh`
/// child, so this process never has a write descriptor to it. Once this
/// returns, that writer has exited and nothing still holds the file open
/// for writing. The path must not exist yet (`set -C`): an existing file may
/// be running, and truncating it would race the same way.
#[cfg(unix)]
#[allow(dead_code)]
pub(crate) fn write_executable(
    path: impl AsRef<std::path::Path>,
    contents: impl AsRef<[u8]>,
) -> std::io::Result<()> {
    let path = path.as_ref();
    executable_writer(
        "write_executable",
        r#"set -Ceu; umask 077; cat >"$1"; chmod 755 "$1""#,
        &[path],
        contents.as_ref(),
    )
    .map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("writing executable {}: {error}", path.display()),
        )
    })
}

/// Copy an executable, such as `CARGO_BIN_EXE_*`, to a new path a test then
/// runs. `std::fs::copy` keeps the source's mode, so its copy is an executable
/// written through a descriptor in this process: the same race as
/// [`write_executable`], and the same owner closes it.
#[cfg(unix)]
#[allow(dead_code)]
pub(crate) fn copy_executable(
    from: impl AsRef<std::path::Path>,
    to: impl AsRef<std::path::Path>,
) -> std::io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    executable_writer(
        "copy_executable",
        r#"set -Ceu; umask 077; cat <"$1" >"$2"; chmod 755 "$2""#,
        &[from, to],
        &[],
    )
    .map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!(
                "copying executable {} to {}: {error}",
                from.display(),
                to.display()
            ),
        )
    })
}

/// Run `script` in a `/bin/sh` child, its paths as `$1`.., never in its text,
/// with `input` on its stdin. Waits for the child and names its failure.
#[cfg(unix)]
#[allow(dead_code)]
fn executable_writer(
    name: &str,
    script: &str,
    paths: &[&std::path::Path],
    input: &[u8],
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut writer = Command::new("/bin/sh")
        .args(["-c", script, name])
        .args(paths)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = writer.stdin.take().expect("a piped stdin");
    let written = stdin.write_all(input);
    // Closing stdin ends `cat`'s input before the wait.
    drop(stdin);
    let output = writer.wait_with_output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "/bin/sh {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    written
}

/// Cache only while a fixture is held. The last owned value removes its
/// scratch; a static cache never retains a directory after the binary exits.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct SharedScratch<T> {
    state: Mutex<Weak<OwnedValue<T>>>,
}

#[allow(dead_code)]
impl<T> SharedScratch<T> {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(Weak::new()),
        }
    }

    pub(crate) fn get(
        &self,
        create: impl FnOnce() -> Option<ScratchValue<T>>,
    ) -> Option<ScratchValue<T>> {
        let mut cached = self
            .state
            .lock()
            .unwrap_or_else(|error| panic!("shared test scratch lock: {error}"));
        if let Some(state) = cached.upgrade() {
            return Some(ScratchValue { state });
        }
        let value = create()?;
        *cached = Arc::downgrade(&value.state);
        Some(value)
    }
}

impl Drop for ScratchRoot {
    fn drop(&mut self) {
        if !self.keep
            && let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("remove test scratch {}: {error}", self.path);
            // Preserve the original panic during unwinding. The checked runner
            // reports and removes the leftover in either case.
            assert!(std::thread::panicking(), "test scratch cleanup failed");
        }
    }
}
