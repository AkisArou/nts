use super::paths::SourcePaths;
use super::{Request, Target, bundle, compile, hash, invocation};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Serialize, Deserialize)]
struct Entry {
    version: u32,
    identity: String,
    archive: String,
    inputs: Vec<compile::Observation>,
    wall_seconds: f64,
    objects: usize,
}

pub(super) fn ensure(
    request: &Request,
    identity: &invocation::Context,
    source: &Path,
    target: &Target,
) -> Result<PathBuf> {
    let directory = request
        .cache
        .join("archives")
        .join(&identity.key)
        .join(&target.name);
    std::fs::create_dir_all(&directory)?;
    let archive = directory.join(format!("lib{}.a", target.name));
    let manifest = directory.join("complete.json");
    // A hit takes no lock: `publish` never shows a reader a manifest beside an
    // archive it does not describe.
    if valid(&manifest, &archive, &identity.key, &identity.source)? {
        return Ok(archive);
    }
    let _writer = super::writer_lock(&directory)?;
    if valid(&manifest, &archive, &identity.key, &identity.source)? {
        return Ok(archive);
    }
    // A future manifest refused above, before even this diagnostic was written.
    // It is the key's own record, so only a build needs to write it.
    std::fs::write(directory.join("invocation.json"), &identity.record)?;
    let start = Instant::now();
    retire(&manifest)?;
    let objects = compile::objects(request, identity, source, target, &directory)?;
    publish(&manifest, &archive, |staged_archive| {
        let output = identity
            .archiver()
            .arg("rcsD")
            .arg(staged_archive)
            .args(&objects)
            .output()?;
        std::fs::write(directory.join("archive.stderr"), &output.stderr)?;
        if !output.status.success() {
            bail!(
                "archiving {} failed: {}",
                target.name,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let entry = Entry {
            version: 2,
            identity: identity.key.clone(),
            archive: hash(&std::fs::read(staged_archive)?),
            inputs: compile::observations(&identity.source, source, target, &directory)?,
            wall_seconds: start.elapsed().as_secs_f64(),
            objects: objects.len(),
        };
        Ok(serde_json::to_vec_pretty(&entry)?)
    })?;
    Ok(archive)
}

/// The first step of a rebuild: the entry stops being a hit before any of it
/// changes.
fn retire(manifest: &Path) -> Result<()> {
    match std::fs::remove_file(manifest) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Publishes a retired entry's archive, then its manifest, each by one rename.
/// A reader without the lock reads the manifest and then the archive, so it
/// sees the old pair, the new pair, no manifest, or a new archive under the
/// old manifest, whose hash then disagrees: a published entry is never seen
/// half written or mixed, and every path a hit returns holds a whole archive.
fn publish(
    manifest: &Path,
    archive: &Path,
    assemble: impl FnOnce(&Path) -> Result<Vec<u8>>,
) -> Result<()> {
    let manifest_bytes = nts_publication::publish(archive, |staged_archive| {
        assemble(staged_archive).map_err(std::io::Error::other)
    })?;
    nts_publication::write(manifest, manifest_bytes)?;
    Ok(())
}

/// Whether the published entry is the key's and still matches what built it.
/// It reads files a writer only ever replaces whole, so it needs no lock; one
/// a writer has just retired reads as no entry.
fn valid(manifest: &Path, archive: &Path, key: &str, paths: &SourcePaths) -> Result<bool> {
    let Some(bytes) = published(manifest)? else {
        return Ok(false);
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(2) {
        bail!(
            "unsupported native dependency manifest version {}; expected 2: {}",
            value.get("version").unwrap_or(&serde_json::Value::Null),
            manifest.display()
        );
    }
    let entry: Entry = serde_json::from_value(value)?;
    if entry.identity != key {
        return Ok(false);
    }
    let Some(bytes) = published(archive)? else {
        return Ok(false);
    };
    if hash(&bytes) != entry.archive {
        return Ok(false);
    }
    for input in entry.inputs {
        let path = paths.resolve(&input.path)?;
        if !std::fs::read(path).is_ok_and(|bytes| hash(&bytes) == input.sha256) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn published(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn source_hash(source: &Path, relative: &str) -> Result<String> {
    let expected = bundle()
        .files
        .get(relative)
        .context("unrecorded upstream source")?;
    let bytes = std::fs::read(source.join(relative))?;
    if hash(&bytes) != *expected {
        bail!("Node source changed: {relative}");
    }
    Ok(expected.clone())
}

#[cfg(test)]
mod tests {
    use super::{Entry, hash, publish, retire, valid};
    use crate::node_deps::compile::Observation;
    use crate::node_deps::paths::{InputPath, SourcePaths};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const SIZE: usize = 1 << 20;

    /// A whole archive image: every byte is `n`, and its length names `n`, so
    /// a truncated or partly overwritten file is never mistaken for one.
    fn image(n: u8) -> Vec<u8> {
        vec![n; SIZE + usize::from(n)]
    }

    fn whole(bytes: &[u8]) -> bool {
        bytes
            .first()
            .is_some_and(|&n| bytes.len() == SIZE + usize::from(n) && bytes.iter().all(|&b| b == n))
    }

    /// One writer keeps corrupting a published entry and rebuilding it through
    /// the production retire-and-publish path while readers check it without
    /// the lock, as a warm `nts node-deps` does. A reader that accepts the
    /// entry must then find a whole archive at the returned path: never a
    /// partial file or one mixing two builds.
    #[test]
    fn lock_free_readers_never_accept_a_partial_or_mixed_entry() {
        let own = crate::scratch::StdScratchDir::in_std_target("native-entry-rebuild-race");
        let root = own.join("source");
        std::fs::create_dir_all(&root).expect("source root");
        std::fs::write(root.join("input.h"), "int input;\n").expect("input");
        let paths = SourcePaths::new(&root).expect("source paths");
        let input = Observation {
            path: InputPath::Bundle("input.h".into()),
            sha256: hash(b"int input;\n"),
        };
        let directory = own.join("entry");
        std::fs::create_dir_all(&directory).expect("entry");
        let manifest = directory.join("complete.json");
        let archive = directory.join("libtest.a");
        let key = "key";
        let build = |n: u8| {
            publish(&manifest, &archive, |staged| {
                std::fs::write(staged, image(n))?;
                Ok(serde_json::to_vec(&Entry {
                    version: 2,
                    identity: key.into(),
                    archive: hash(&image(n)),
                    inputs: vec![Observation {
                        path: input.path.clone(),
                        sha256: input.sha256.clone(),
                    }],
                    wall_seconds: 0.0,
                    objects: 1,
                })?)
            })
            .expect("publish entry");
        };
        build(0);
        let stop = AtomicBool::new(false);
        let (hits, misses) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        if valid(&manifest, &archive, key, &paths).expect("lock-free check") {
                            // The linker opens the path later, while rebuilds go on.
                            for _ in 0..16 {
                                let bytes = std::fs::read(&archive).expect("accepted archive");
                                assert!(
                                    whole(&bytes),
                                    "a reader accepted a path to a partial or mixed archive"
                                );
                            }
                            hits.fetch_add(1, Ordering::Relaxed);
                        } else {
                            misses.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
            }
            for round in 0..=u8::MAX {
                // An outside fault replaces the archive: the entry no longer
                // matches its manifest, and the writer rebuilds it.
                nts_publication::write(&archive, image(round | 1)).expect("corrupt entry");
                let _writer = crate::node_deps::writer_lock(&directory).expect("writer lock");
                assert!(!valid(&manifest, &archive, key, &paths).expect("locked check"));
                retire(&manifest).expect("retire");
                build(round & !1);
            }
            stop.store(true, Ordering::Relaxed);
        });
        let (hits, misses) = (hits.into_inner(), misses.into_inner());
        assert!(
            hits > 0 && misses > 0,
            "the race ran both ways: {hits} hits, {misses} misses"
        );
    }
}
