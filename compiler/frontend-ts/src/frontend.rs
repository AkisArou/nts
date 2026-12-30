//! In-process TypeScript capture, including nts's generated/source stages.

mod driver;

use std::num::NonZeroU16;
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use nts_frontend_tsrs::{self as native, ProjectSpec, SessionOptions};
use nts_semantic_schema::{SemanticSnapshot, SnapshotError};

use crate::{FrontendStats, generated::Generated, transform::SourceTransform};

/// The sole native frontend configuration. Session state and borrowed checker
/// views stay on the checking thread; only an owned snapshot returns.
#[derive(Debug)]
pub struct Frontend {
    options: SessionOptions,
    project_override: Option<(Utf8PathBuf, ProjectSpec)>,
    generated: Option<Box<dyn Generated>>,
    transform: Option<Box<dyn SourceTransform>>,
    added: Vec<Utf8PathBuf>,
    stats: FrontendStats,
}

impl Frontend {
    /// Capture a program and the source provider needed by its Node timers.
    ///
    /// # Errors
    /// Native capture or selection of the timer implementation failed.
    pub fn snapshot_for_compilation(
        &mut self,
        config: &Utf8Path,
    ) -> Result<SemanticSnapshot, SnapshotError> {
        self.snapshot_with_source_providers(config, |_| Ok(None), |_, ()| Ok(None))
    }

    /// Capture the ordinary program once and append its checked provider sources.
    /// The provider project has a private library and module-resolution scope.
    /// Both planning and binding execute on the original checking thread.
    ///
    /// # Errors
    /// The application or provider capture failed, or a planning callback rejected it.
    pub fn snapshot_with_source_providers<P, E: From<SnapshotError> + Send>(
        &mut self,
        config: &Utf8Path,
        plan: impl FnOnce(&SemanticSnapshot) -> Result<Option<(crate::planning::BundledProject, P)>, E>
        + Send,
        mut extend: impl FnMut(
            &mut SemanticSnapshot,
            P,
        ) -> Result<Option<(crate::planning::BundledProject, P)>, E>
        + Send,
    ) -> Result<SemanticSnapshot, E> {
        let started = Instant::now();
        let config = self.options.cwd.join(config);
        let snapshot = native::run(self.options.clone(), |session| -> Result<_, E> {
            let mut timers = crate::node_timers::TimerPlanner::new();
            let mut captured =
                driver::capture_with_plan(self, session, &config, &mut timers, false)?;
            timers.bind(&mut captured.snapshot, &captured.plan)?;
            let snapshot = captured.snapshot;
            if snapshot.has_errors() {
                return Ok(snapshot);
            }
            let Some(initial) = plan(&snapshot)? else {
                return Ok(snapshot);
            };
            let project_root = driver::project_spec(self, &config)?
                .config_path
                .parent()
                .ok_or_else(|| {
                    SnapshotError::Project("the requested config has no parent directory".into())
                })?
                .to_owned();
            let mut snapshot = snapshot;
            let mut next = Some(initial);
            while let Some((project, plan)) = next {
                snapshot = driver::capture_provider(session, &project_root, &project, snapshot)?;
                next = extend(&mut snapshot, plan)?;
            }
            snapshot.validate()?;
            Ok(snapshot)
        })?;
        self.stats = driver::stats(&snapshot, started.elapsed());
        Ok(snapshot)
    }

    /// Inspect the checked syntax and request rendered types only where a
    /// consumer needs them. No semantic type graph is built. Each callback
    /// runs on the native session thread; only its owned result leaves it.
    ///
    /// # Errors
    /// A program cannot be loaded, its syntax cannot be captured, or the
    /// visitor returns an error.
    pub fn inspect<R: Send, E: From<SnapshotError> + Send>(
        &self,
        config: &Utf8Path,
        visitor: impl FnMut(
            &crate::transform::TransformInput<'_>,
            &crate::transform::NodeTypes<'_>,
        ) -> Result<R, E>
        + Send,
    ) -> Result<Vec<R>, E> {
        let config = if config.is_absolute() {
            config.to_owned()
        } else {
            self.options.cwd.join(config)
        };
        let spec = driver::project_spec(self, &config).map_err(E::from)?;
        native::run(self.options.clone(), |session| {
            driver::inspect(session, spec, visitor)
        })
    }

    /// Inspect the checked sources after generated roots and source transforms
    /// have settled through the same driver stages as [`Self::snapshot`].
    /// Native handles remain on the session thread; the visitor returns owned
    /// data only. This does not build a full semantic graph or lower a program.
    ///
    /// # Errors
    /// Source stages do not settle, syntax capture fails, or the visitor fails.
    pub fn inspect_sources<R: Send, E: From<SnapshotError> + Send>(
        &mut self,
        config: &Utf8Path,
        visitor: impl FnMut(
            &crate::transform::TransformInput<'_>,
            &crate::transform::NodeTypes<'_>,
        ) -> Result<R, E>
        + Send,
    ) -> Result<Vec<R>, E> {
        let config = if config.is_absolute() {
            config.to_owned()
        } else {
            self.options.cwd.join(config)
        };
        native::run(self.options.clone(), |session| {
            driver::inspect_sources(self, session, &config, visitor)
        })
    }

    /// `cwd` is explicit and absolute. No process directory or environment is
    /// changed while checking a project.
    #[must_use]
    pub fn new(cwd: impl Into<Utf8PathBuf>) -> Self {
        Self {
            options: SessionOptions::new(cwd),
            project_override: None,
            generated: None,
            transform: None,
            added: Vec::new(),
            stats: FrontendStats::default(),
        }
    }

    /// Use the caller's resolved project when capturing the named config.
    /// The spec owns any generated config text and enters the host before
    /// opening the first revision.
    #[must_use]
    pub fn with_project_spec(mut self, named: &Utf8Path, spec: ProjectSpec) -> Self {
        self.project_override = Some((self.options.cwd.join(named), spec));
        self
    }

    /// Default: the native compiler chooses its checker pool size. Batch
    /// runners set this to one for each isolated worker process.
    #[must_use]
    pub fn with_checkers(mut self, count: NonZeroU16) -> Self {
        self.options.checker_count = Some(count);
        self
    }

    #[must_use]
    pub fn with_library_path(mut self, path: Utf8PathBuf) -> Self {
        self.options.library_path = Some(path);
        self
    }

    #[must_use]
    pub fn with_generated(mut self, generated: Box<dyn Generated>) -> Self {
        self.generated = Some(generated);
        self
    }

    #[must_use]
    pub fn with_transform(mut self, transform: Box<dyn SourceTransform>) -> Self {
        self.transform = Some(transform);
        self
    }

    #[must_use]
    pub fn with_added(mut self, files: &[Utf8PathBuf]) -> Self {
        self.added = files
            .iter()
            .map(|path| {
                if path.is_absolute() {
                    path.clone()
                } else {
                    self.options.cwd.join(path)
                }
            })
            .collect();
        self
    }
}

impl Frontend {
    /// Select a plan inside the capture's one native checker session. With no
    /// source roots added, finish the same syntax arena without another check.
    /// With roots, settle exactly one complete closure and verify the final
    /// world before finishing its semantic graph. A mismatch is an error.
    ///
    /// # Errors
    /// Loading/capture/source stages fail, the planner rejects a world, or its
    /// requested source closure is invalid.
    pub fn snapshot_with_plan<P: crate::planning::CapturePlanner>(
        &mut self,
        config: &Utf8Path,
        planner: &mut P,
    ) -> Result<crate::planning::PlannedSnapshot<P::Plan>, P::Error> {
        let started = Instant::now();
        let config = if config.is_absolute() {
            config.to_owned()
        } else {
            self.options.cwd.join(config)
        };
        let result = native::run(self.options.clone(), |session| {
            driver::capture_with_plan(self, session, &config, planner, true)
        })?;
        self.stats = driver::stats(&result.snapshot, started.elapsed());
        Ok(result)
    }

    /// Capture the requested program through the native checker.
    ///
    /// # Errors
    /// Loading, syntax capture, or semantic graph validation failed.
    pub fn snapshot(&mut self, config: &Utf8Path) -> Result<SemanticSnapshot, SnapshotError> {
        let started = Instant::now();
        let config = if config.is_absolute() {
            config.to_owned()
        } else {
            self.options.cwd.join(config)
        };
        let snapshot = native::run(self.options.clone(), |session| {
            driver::capture(self, session, &config)
        })?;
        self.stats = driver::stats(&snapshot, started.elapsed());
        Ok(snapshot)
    }

    /// Work measured by the most recent capture.
    #[must_use]
    pub fn stats(&self) -> FrontendStats {
        self.stats
    }

    /// Configuration and source-stage identities that determine a capture.
    #[must_use]
    pub fn identity(&self) -> String {
        format!(
            "native:{:032x}:{:?}:{:?}:{}:{}:{:?}",
            crate::FRONTEND_STAMP,
            self.options.checker_count,
            self.options.library_path,
            self.generated
                .as_ref()
                .map_or_else(String::new, |generated| generated.identity()),
            self.transform
                .as_ref()
                .map_or_else(String::new, |transform| transform.identity()),
            self.added
        )
    }
}
