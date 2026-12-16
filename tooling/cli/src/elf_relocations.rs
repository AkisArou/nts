//! Packed relative relocations for GNU/Linux x86-64 executables.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};

const PACK: &str = "-Wl,-z,pack-relative-relocs";
const SHT_DYNAMIC: usize = 6;
const SHT_GNU_VERNEED: usize = 0x6fff_fffe;
const DT_RELR: usize = 36;
const VER_FLG_WEAK: usize = 2;

pub(super) fn eligible(
    target: &str,
    x86_64: bool,
    shared: bool,
    validated_driver: bool,
    dependency_flags: &[String],
) -> bool {
    // A speculative link changes -o. Dependency flags can supply hidden
    // relocation policy, or request outputs named relative to that path.
    target == "linux-gnu" && x86_64 && !shared && validated_driver && dependency_flags.is_empty()
}

/// A driver alias can discover a different default config than the canonical
/// executable used by the bundled archive build. Inspect the actual driver's
/// link plan without running it, and leave implicit configs and specs in charge.
pub(super) fn uses_builtin_driver_policy(command: &Command, artifact: &Path) -> bool {
    let Ok(artifact) = std::path::absolute(artifact) else {
        return false;
    };
    command_to(command, &artifact)
        .env("LC_ALL", "C")
        .arg("-###")
        .output()
        .is_ok_and(|plan| {
            let plan_text = String::from_utf8_lossy(&plan.stderr);
            plan.status.success()
                && plan_text
                    .lines()
                    .any(|line| line.contains("clang version ") || line == "Using built-in specs.")
                && !plan_text.lines().any(|line| {
                    let line = line.trim_start();
                    line.starts_with("Configuration file:")
                        || line.starts_with("Reading specs from ")
                })
        })
}

/// Publish only the selected ELF. If the packed form is unusable, its
/// ordinary replacement is produced in the same private staging claim.
pub(super) fn link(command: &Command, artifact: &Path) -> Result<()> {
    let artifact = std::path::absolute(artifact)?;
    nts_publication::publish(&artifact, |candidate| {
        let packed = command_to(command, candidate).arg(PACK).output()?;
        if packed.status.success() && keep_link(std::fs::File::open(candidate)?) {
            return Ok(());
        }
        match std::fs::remove_file(candidate) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let output = command_to(command, candidate).output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "ordinary link failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(())
    })
    .with_context(|| format!("linking {}", artifact.display()))
}

fn command_to(command: &Command, candidate: &Path) -> Command {
    let mut link = Command::new(command.get_program());
    link.args(command.get_args());
    let mut output = candidate;
    if let Some(directory) = command.get_current_dir() {
        link.current_dir(directory);
        output = candidate.strip_prefix(directory).unwrap_or(candidate);
    }
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => link.env(key, value),
            None => link.env_remove(key),
        };
    }
    link.arg("-o").arg(output);
    link
}

/// An ignored option can leave an ordinary ELF. A packed ELF needs the libc
/// marker and an independent requirement already imposing the loader floor.
pub(super) fn keep_link(mut input: impl Read + Seek) -> bool {
    known_link(&mut input).unwrap_or(false)
}

fn known_link(input: &mut (impl Read + Seek)) -> Option<bool> {
    let length = usize::try_from(input.seek(SeekFrom::End(0)).ok()?).ok()?;
    let mut read = |offset: usize, size: usize| {
        if offset.checked_add(size)? > length {
            return None;
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).ok()?;
        bytes.resize(size, 0);
        input.seek(SeekFrom::Start(offset as u64)).ok()?;
        input.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    let header = read(0, 64)?;
    // The link policy targets little-endian ELF64 x86-64 only.
    if header.get(..7)? != b"\x7fELF\x02\x01\x01" || number::<2>(&header, 18)? != 62 {
        return None;
    }
    let start = number::<8>(&header, 40)?;
    let size = number::<2>(&header, 58)?;
    let count = number::<2>(&header, 60)?;
    if size != 64 || count == 0 {
        return None;
    }
    let sections = read(start, size.checked_mul(count)?)?;
    let (headers, _) = sections.as_chunks::<64>();
    let find = |kind| {
        headers
            .iter()
            .find(|header| number::<4>(*header, 4) == Some(kind))
    };
    let Some(dynamic) = find(SHT_DYNAMIC) else {
        return Some(true);
    };
    let dynamic = section_contents(&mut read, dynamic)?;
    let (entries, remainder) = dynamic.as_chunks::<16>();
    if !remainder.is_empty() {
        return None;
    }
    let packed = entries
        .iter()
        .take_while(|entry| number::<8>(*entry, 0) != Some(0))
        .any(|entry| number::<8>(entry, 0) == Some(DT_RELR));
    let Some(needs) = find(SHT_GNU_VERNEED) else {
        return Some(!packed);
    };
    let strings_at = number::<4>(needs, 40)?.checked_mul(64)?;
    let strings = section_contents(&mut read, span(&sections, strings_at, 64)?)?;
    let needs = section_contents(&mut read, needs)?;
    version_floor(&strings, &needs, packed)
}

fn section_contents(
    read: &mut impl FnMut(usize, usize) -> Option<Vec<u8>>,
    header: &[u8],
) -> Option<Vec<u8>> {
    read(number::<8>(header, 24)?, number::<8>(header, 32)?)
}

fn version_floor(strings: &[u8], mut list: &[u8], packed: bool) -> Option<bool> {
    let mut marker = false;
    let mut floor = false;
    loop {
        let library = name(strings, number::<4>(list, 4)?)?;
        let mut auxiliary = list.get(number::<4>(list, 8)?..)?;
        let count = number::<2>(list, 2)?;
        for index in 0..count {
            let requirement = name(strings, number::<4>(auxiliary, 8)?)?;
            if number::<2>(auxiliary, 4)? & VER_FLG_WEAK == 0 {
                marker |= library == b"libc.so.6" && requirement == b"GLIBC_ABI_DT_RELR";
                floor |= glibc_library(library) && supports_relr(requirement);
            }
            if index + 1 < count {
                let next = number::<4>(auxiliary, 12)?;
                if next < 16 {
                    return None;
                }
                auxiliary = auxiliary.get(next..)?;
            }
        }
        let next = number::<4>(list, 12)?;
        if next == 0 {
            return Some(if marker { floor } else { !packed });
        }
        if next < 16 {
            return None;
        }
        list = list.get(next..)?;
    }
}

fn number<const N: usize>(bytes: &[u8], offset: usize) -> Option<usize> {
    let field = span(bytes, offset, N)?;
    let mut value = [0; 8];
    value[..N].copy_from_slice(field);
    usize::try_from(u64::from_le_bytes(value)).ok()
}

fn span(bytes: &[u8], offset: usize, size: usize) -> Option<&[u8]> {
    bytes.get(offset..offset.checked_add(size)?)
}

fn name(bytes: &[u8], offset: usize) -> Option<&[u8]> {
    bytes
        .get(offset..)?
        .split_inclusive(|byte| *byte == 0)
        .next()?
        .strip_suffix(&[0])
}

fn glibc_library(name: &[u8]) -> bool {
    matches!(
        name,
        b"libc.so.6"
            | b"libm.so.6"
            | b"libmvec.so.1"
            | b"libpthread.so.0"
            | b"libdl.so.2"
            | b"librt.so.1"
            | b"ld-linux-x86-64.so.2"
            | b"libresolv.so.2"
            | b"libutil.so.1"
            | b"libanl.so.1"
    )
}

fn supports_relr(requirement: &[u8]) -> bool {
    let Some(version) = requirement.strip_prefix(b"GLIBC_") else {
        return false;
    };
    let mut parts = version.split(|byte| *byte == b'.');
    let parse = |part| std::str::from_utf8(part).ok()?.parse::<u32>().ok();
    parts
        .next()
        .and_then(parse)
        .zip(parts.next().and_then(parse))
        .is_some_and(|version| version >= (2, 36))
}
