//! Packed relative relocations for GNU/Linux x86-64 executables.

use std::cell::OnceCell;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};

const PACK: &str = "-Wl,-z,pack-relative-relocs";
const SHT_DYNAMIC: usize = 6;
const SHT_GNU_VERNEED: usize = 0x6fff_fffe;
const DT_RELR: usize = 36;
const VER_FLG_WEAK: usize = 2;
const RELR_GLIBC: (u32, u32) = (2, 36);

/// One lazy answer for the build's default native executable driver. The
/// eligibility check excludes other targets and caller-supplied link options.
#[derive(Default)]
pub(super) struct DriverPolicy(OnceCell<Option<Packing>>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Packing {
    Plain,
    TryPacked,
}

impl DriverPolicy {
    pub(super) fn packing(&self, command: &Command, artifact: &Path) -> Option<Packing> {
        *self.0.get_or_init(|| {
            uses_builtin_driver_policy(command, artifact).then(|| {
                if driver_glibc_version(command).is_some_and(|version| version < RELR_GLIBC) {
                    Packing::Plain
                } else {
                    Packing::TryPacked
                }
            })
        })
    }
}

pub(super) fn eligible(
    target: &str,
    native_x86_64: bool,
    shared: bool,
    validated_driver: bool,
    dependency_flags: &[String],
) -> bool {
    // A speculative link changes -o. Dependency flags can supply hidden
    // relocation policy, or request outputs named relative to that path.
    target == "linux-gnu"
        && native_x86_64
        && !shared
        && validated_driver
        && dependency_flags.is_empty()
}

/// A driver alias can discover a different default config than the canonical
/// executable used by the bundled archive build. Inspect the actual driver's
/// link plan without running it, and leave implicit configs and specs in charge.
fn uses_builtin_driver_policy(command: &Command, artifact: &Path) -> bool {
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

/// Ask the selected driver for its libc. A missing or unreadable version
/// leaves the finished ELF check in charge.
fn driver_glibc_version(command: &Command) -> Option<(u32, u32)> {
    let found = driver_command(command)
        .arg("-print-file-name=libc.so.6")
        .output()
        .ok()?;
    let path = Path::new(std::str::from_utf8(&found.stdout).ok()?.trim_end());
    if !found.status.success() || !path.is_absolute() {
        return None;
    }
    let banner = Command::new(path).env("LC_ALL", "C").output().ok()?;
    let first_line = std::str::from_utf8(&banner.stdout).ok()?.lines().next()?;
    if !banner.status.success() || !first_line.starts_with("GNU C Library ") {
        return None;
    }
    let (_, version) = first_line.rsplit_once(" release version ")?;
    let version = version.split(',').next()?.trim_end_matches('.');
    glibc_version(version)
}

/// Publish only the selected ELF. If the packed form is unusable, its
/// ordinary replacement is produced in the same private staging claim.
pub(super) fn link(command: &Command, artifact: &Path, packing: Packing) -> Result<()> {
    let artifact = std::path::absolute(artifact)?;
    nts_publication::publish(&artifact, |candidate| {
        if packing == Packing::TryPacked && try_packed(command, candidate)? {
            return Ok(());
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

fn try_packed(command: &Command, candidate: &Path) -> io::Result<bool> {
    let packed = command_to(command, candidate).arg(PACK).output()?;
    if packed.status.success() && std::fs::File::open(candidate).is_ok_and(keep_link) {
        return Ok(true);
    }
    match std::fs::remove_file(candidate) {
        Ok(()) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn command_to(command: &Command, candidate: &Path) -> Command {
    let mut link = driver_command(command);
    link.args(command.get_args());
    let output = command
        .get_current_dir()
        .and_then(|directory| candidate.strip_prefix(directory).ok())
        .unwrap_or(candidate);
    link.arg("-o").arg(output);
    link
}

fn driver_command(command: &Command) -> Command {
    let mut link = Command::new(command.get_program());
    if let Some(directory) = command.get_current_dir() {
        link.current_dir(directory);
    }
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => link.env(key, value),
            None => link.env_remove(key),
        };
    }
    link
}

/// An ignored option can leave an ordinary ELF. A packed ELF needs the libc
/// marker and an independent requirement already imposing the loader floor.
fn keep_link(mut input: impl Read + Seek) -> bool {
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
    std::str::from_utf8(requirement)
        .ok()
        .and_then(|name| glibc_version(name.strip_prefix("GLIBC_")?))
        .is_some_and(|version| version >= RELR_GLIBC)
}

fn glibc_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elf_with_relative_relocations(packed: bool, requirements: &[&str]) -> Vec<u8> {
        let dynamic = 64 + 4 * 64;
        let needs = dynamic + 32;
        let names = needs + 16 * (1 + requirements.len());
        let mut elf = vec![0; names];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        let put = |bytes: &mut [u8], at: usize, width: usize, value: u64| {
            bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        };
        put(&mut elf, 18, 2, 62);
        put(&mut elf, 40, 8, 64);
        put(&mut elf, 58, 2, 64);
        put(&mut elf, 60, 2, 4);
        put(&mut elf, 128 + 4, 4, 6);
        put(&mut elf, 128 + 24, 8, dynamic as u64);
        put(&mut elf, 128 + 32, 8, 32);
        if packed {
            put(&mut elf, dynamic, 8, 36);
        }
        if !requirements.is_empty() {
            put(&mut elf, 192 + 4, 4, 0x6fff_fffe);
            put(&mut elf, 192 + 24, 8, needs as u64);
            put(&mut elf, 192 + 32, 8, (names - needs) as u64);
            put(&mut elf, 192 + 40, 4, 3);
            put(&mut elf, 256 + 4, 4, 3);
            put(&mut elf, 256 + 24, 8, names as u64);
            put(&mut elf, needs, 2, 1);
            put(&mut elf, needs + 2, 2, requirements.len() as u64);
            put(&mut elf, needs + 4, 4, 1);
            put(&mut elf, needs + 8, 4, 16);
            elf.extend_from_slice(b"\0libc.so.6\0");
            for (index, requirement) in requirements.iter().enumerate() {
                let auxiliary = needs + 16 * (index + 1);
                let name_at = (elf.len() - names) as u64;
                put(&mut elf, auxiliary + 8, 4, name_at);
                if index + 1 < requirements.len() {
                    put(&mut elf, auxiliary + 12, 4, 16);
                }
                elf.extend_from_slice(requirement.as_bytes());
                elf.push(0);
            }
            let names_size = (elf.len() - names) as u64;
            put(&mut elf, 256 + 32, 8, names_size);
        }
        elf
    }

    #[test]
    fn packed_relocations_keep_the_existing_glibc_floor() {
        let elf = |requirements: &[&str]| elf_with_relative_relocations(true, requirements);
        let keep = |bytes: &[u8]| keep_link(std::io::Cursor::new(bytes));
        for version in ["GLIBC_2.36", "GLIBC_2.38", "GLIBC_2.40"] {
            assert!(keep(&elf(&[version, "GLIBC_ABI_DT_RELR"])));
        }
        for requirements in [
            &["GLIBC_2.9", "GLIBC_2.35", "GLIBC_ABI_DT_RELR"][..],
            &["GLIBC_ABI_DT_RELR"][..],
            &["GLIBC_2.38"][..],
            &[][..],
        ] {
            assert!(!keep(&elf(requirements)), "{requirements:?}");
        }
        assert!(keep(&elf_with_relative_relocations(false, &[])));
        let mut weak_floor = elf(&["GLIBC_2.38", "GLIBC_ABI_DT_RELR"]);
        let first_version_flags = 64 + 4 * 64 + 32 + 16 + 4;
        weak_floor[first_version_flags] = 2;
        assert!(!keep(&weak_floor));
        assert!(!keep(&elf_with_relative_relocations(
            false,
            &["GLIBC_2.34", "GLIBC_ABI_DT_RELR"]
        )));
    }

    #[test]
    fn android_and_cross_targets_keep_plain_relocations() {
        assert!(eligible("linux-gnu", true, false, true, &[]));
        for (platform, native_x86_64, shared) in [
            ("macos-11.0", true, false),
            ("windows", true, false),
            ("linux-gnu", false, false),
            ("android", true, false),
            ("linux-musl", true, false),
            ("wasm", false, false),
            ("linux-gnu", true, true),
        ] {
            assert!(!eligible(platform, native_x86_64, shared, true, &[]));
        }
        assert!(!eligible("linux-gnu", true, false, false, &[]));
    }

    #[test]
    fn packed_relocations_defer_to_resolved_dependency_arguments() {
        for options in [
            &["-Wl,-z,nopack-relative-relocs"][..],
            &["-Wl,@/absolute/ld.rsp"],
            &["-Xlinker", "@/absolute/ld.rsp"],
            &["@driver.rsp"],
            &["--config=/absolute/policy.cfg"],
            &["--config", "/absolute/policy.cfg"],
            &["-Wl,-Map=%"],
            &["-Xlinker", "--dependency-file=/absolute/link.d"],
            &["-static-pie"],
        ] {
            let flags: Vec<_> = options.iter().map(|option| (*option).to_owned()).collect();
            assert!(
                !eligible("linux-gnu", true, false, true, &flags),
                "{options:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn packed_relocations_defer_to_the_driver_plan() {
        let scratch = crate::scratch::StdScratchDir::in_std_target("link-driver-policy");
        let artifact = scratch.join("program");
        for (diagnostic, eligible) in [
            ("clang version 23\n", true),
            ("clang version 23\nConfiguration file: host.cfg\n", false),
            ("Using built-in specs.\n", true),
            (
                "Using built-in specs.\nReading specs from host.specs\n",
                false,
            ),
            ("unrecognized driver\n", false),
        ] {
            let mut driver = Command::new("sh");
            driver
                .args([
                    "-c",
                    "test \"$3\" = '-###' || exit 1; printf '%s' \"$PLAN\" >&2",
                    "link",
                ])
                .env("PLAN", diagnostic);
            assert_eq!(
                uses_builtin_driver_policy(&driver, &artifact),
                eligible,
                "{diagnostic:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn packed_relocations_publish_the_selected_link() {
        let scratch = crate::scratch::StdScratchDir::in_std_target("packed-elf-link");
        let packed = elf_with_relative_relocations(true, &["GLIBC_2.36", "GLIBC_ABI_DT_RELR"]);
        let fixture = scratch.join("packed.elf");
        std::fs::write(&fixture, &packed).expect("writing the packed ELF fixture");
        let plain = elf_with_relative_relocations(false, &["GLIBC_2.35"]);
        let plain_fixture = scratch.join("plain.elf");
        std::fs::write(&plain_fixture, &plain).expect("writing the plain ELF fixture");
        let low_floor = scratch.join("low-floor.elf");
        std::fs::write(
            &low_floor,
            elf_with_relative_relocations(true, &["GLIBC_2.34", "GLIBC_ABI_DT_RELR"]),
        )
        .expect("writing the lower-floor ELF fixture");
        let script = r#"#!/bin/sh
    if [ "$1" = -print-file-name=libc.so.6 ]; then
        printf 'libc\n' >> "$LINK_TRACE"
        printf '%s\n' "$LIBC"
        exit
    fi
    mode=ordinary
    while [ "$#" -gt 0 ]; do
        case "$1" in
            -o) output=$2; shift ;;
            '-###')
                printf 'plan\n' >> "$LINK_TRACE"
                printf 'clang version 23\n' >&2
                exit 0 ;;
            -Wl,-z,pack-relative-relocs) mode=packed ;;
        esac
        shift
    done
    printf '%s\n' "$mode" >> "$LINK_TRACE"
    if [ "$mode" = ordinary ]; then
        cp "$PLAIN_FIXTURE" "$output"
    else
        [ "$LINK_SUPPORT" != unsupported ] && cp "$LINK_FIXTURE" "$output"
    fi
    "#;
        let driver_path = scratch.join("driver");
        crate::scratch::write_executable(&driver_path, script).expect("writing the link driver");
        for (support, version, attempts, expected) in [
            ("supported", "2.36", "packed\n", &packed),
            ("older", "2.35", "ordinary\n", &plain),
            ("legacy", "2.17, with vendor details", "ordinary\n", &plain),
            ("unknown", "unknown", "packed\n", &packed),
            ("unsupported", "2.36", "packed\nordinary\n", &plain),
            ("low-floor", "2.36", "packed\nordinary\n", &plain),
        ] {
            let libc = scratch.join(format!("{support}-libc.so.6"));
            crate::scratch::write_executable(
                &libc,
                format!("#!/bin/sh\necho 'GNU C Library stable release version {version}.'\n")
                    .as_bytes(),
            )
            .expect("writing the driver-selected libc version reporter");
            let trace = scratch.join(format!("{support}.log"));
            let mut driver = Command::new(&driver_path);
            driver
                .env("LINK_TRACE", &trace)
                .env("LIBC", libc)
                .env("PLAIN_FIXTURE", &plain_fixture)
                .env("LINK_SUPPORT", support)
                .env(
                    "LINK_FIXTURE",
                    if support == "low-floor" {
                        &low_floor
                    } else {
                        &fixture
                    },
                );
            let policy = DriverPolicy::default();
            for product in 0..2 {
                let artifact = scratch.join(format!("{support}-{product}"));
                let packing = policy
                    .packing(&driver, &artifact)
                    .expect("using built-in policy");
                link(&driver, &artifact, packing).expect("linking the product");
                assert_eq!(&std::fs::read(artifact).expect("linked product"), expected);
            }
            assert_eq!(
                std::fs::read_to_string(trace).expect("link trace"),
                format!("plan\nlibc\n{attempts}{attempts}"),
                "{support}"
            );
        }
    }
}
